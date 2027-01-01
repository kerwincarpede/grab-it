use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use image::RgbaImage;
use serde::{Deserialize, Serialize};
use tauri::{
    Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, PhysicalSize, State,
    WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

use crate::rt::{AppHandle, WebviewWindow};
use crate::windows::E2eBrowserArgs;
use crate::{
    actions,
    capture::{self, CaptureMode, CapturedPointer, CssRect, Foreground, Rect},
    screen::{self, MonitorInfo, WindowInfo},
    settings::AfterCapture,
};

pub const LABEL_PREFIX: &str = "overlay-";

const START_EVENT: &str = "overlay-start";

const CHOICE_EVENT: &str = "overlay-choice";

const HOLD_EVENT: &str = "overlay-hold";

const CONFIRM_EVENT: &str = "overlay-confirm";

#[cfg(target_os = "windows")]
const REVEALED_EVENT: &str = "overlay-revealed";

const INSTANT: bool = cfg!(target_os = "macos");

const PAGE: &str = if INSTANT {
    "index.html#/overlay?instant"
} else if cfg!(target_os = "windows") {
    "index.html#/overlay?windows"
} else {
    "index.html#/overlay"
};

type Encoded = Arc<OnceLock<Result<Vec<u8>, String>>>;

struct Frame {
    monitor: MonitorInfo,
    image: Arc<RgbaImage>,
    encoded: Encoded,
    responded: bool,
    opaque: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Intent {
    #[default]
    Capture,
    Text,
    #[serde(rename = "color")]
    Colour,
    Record,
    Scroll,
}

struct Session {
    id: u64,
    mode: CaptureMode,
    intent: Intent,
    all_in_one: bool,
    restore_region: bool,
    choice: Option<Choice>,
    foreground: Foreground,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    previous_app: Option<u32>,
    opened: Instant,
    holders: Vec<String>,
    frames: HashMap<String, Frame>,
    windows: Vec<WindowInfo>,
    pointer: Option<Box<crate::pointer::Snapshot>>,
    #[cfg(target_os = "windows")]
    freeze: Option<crate::freeze::Freeze>,
}

#[cfg_attr(target_os = "windows", allow(clippy::large_enum_variant))]
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Opening {
        id: u64,
        chooser: bool,
        since: Instant,
    },
    Open(Session),
}

#[derive(Default)]
pub struct OverlayState(Mutex<Phase>);

impl OverlayState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Phase> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    #[cfg(test)]
    pub(crate) fn seed_open_session(&self, labels: &[&str]) {
        let frames = labels
            .iter()
            .enumerate()
            .map(|(index, &label)| {
                (
                    label.to_owned(),
                    Frame {
                        monitor: MonitorInfo {
                            index,
                            name: format!("monitor-{index}"),
                            x: (index as i32) * 1920,
                            y: 0,
                            width: 1920,
                            height: 1080,
                            scale_factor: 1.0,
                            is_primary: index == 0,
                        },
                        image: Arc::new(RgbaImage::new(4, 4)),
                        encoded: Encoded::default(),
                        responded: true,
                        opaque: false,
                    },
                )
            })
            .collect();
        *self.lock() = Phase::Open(Session {
            id: NEXT_SESSION.fetch_add(1, Ordering::Relaxed),
            mode: CaptureMode::Region,
            intent: Intent::Capture,
            all_in_one: false,
            restore_region: false,
            choice: None,
            foreground: Foreground::default(),
            previous_app: None,
            opened: Instant::now(),
            holders: Vec::new(),
            frames,
            windows: Vec::new(),
            pointer: None,
            #[cfg(target_os = "windows")]
            freeze: None,
        });
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LastRegion {
    pub monitor: MonitorInfo,
    pub rect: Rect,
}

#[derive(Default)]
pub struct LastRegionState(Mutex<Option<LastRegion>>);

impl LastRegionState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Option<LastRegion>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub fn same_monitor<'a>(
    wanted: &MonitorInfo,
    monitors: &'a [MonitorInfo],
) -> Option<&'a MonitorInfo> {
    let alike = || {
        monitors.iter().filter(|m| {
            m.name == wanted.name && m.width == wanted.width && m.height == wanted.height
        })
    };
    alike()
        .find(|m| (m.x, m.y) == (wanted.x, wanted.y))
        .or_else(|| alike().find(|m| m.index == wanted.index))
        .or_else(|| alike().next())
}

pub fn find_monitor<'a>(
    wanted: &MonitorInfo,
    monitors: &'a [MonitorInfo],
) -> Option<&'a MonitorInfo> {
    same_monitor(wanted, monitors).or_else(|| {
        monitors.iter().find(|m| {
            m.width == wanted.width && m.height == wanted.height && m.index == wanted.index
        })
    })
}

pub fn capture_last_region(
    app: &AppHandle,
) -> Result<(RgbaImage, f64, Option<CapturedPointer>), String> {
    let last = app
        .state::<LastRegionState>()
        .lock()
        .clone()
        .ok_or("Capture a region first, then this captures the same area again.")?;
    capture_region_now(&last)
}

fn capture_region_now(
    region: &LastRegion,
) -> Result<(RgbaImage, f64, Option<CapturedPointer>), String> {
    let monitors = screen::monitors()?;
    let monitor = find_monitor(&region.monitor, &monitors)
        .ok_or("The monitor the last region was on is no longer connected.")?;
    let snapshot = crate::pointer::snapshot();
    let image = screen::capture_monitor(monitor.index)?;
    let cropped = capture::crop(&image, region.rect).ok_or("the last region is off screen")?;
    let pointer = snapshot.and_then(|snapshot| {
        snapshot.place_on_monitor(monitor, image.dimensions(), Some(region.rect))
    });
    Ok((cropped, monitor.scale_factor, pointer))
}

const TIMED_WHILE_OPEN: &str =
    "The timed capture was skipped, because another capture was open when its time was up.";

pub fn timed_capture_blocked(app: &AppHandle) -> bool {
    if crate::scroll::holds_back_another(app) {
        return true;
    }
    if is_open(app) {
        clear_stale(app);
    }
    let blocked = is_open(app);
    if blocked {
        actions::report_failure(app, TIMED_WHILE_OPEN);
    }
    blocked
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);

fn next_label() -> String {
    format!(
        "{LABEL_PREFIX}{}",
        NEXT_WINDOW.fetch_add(1, Ordering::Relaxed)
    )
}

struct Spare {
    label: String,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
}

#[derive(Default)]
pub struct SpareState(Mutex<Vec<Spare>>);

impl SpareState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Spare>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

const PREWARM_DELAY: Duration = Duration::from_millis(400);

pub fn prewarm_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(PREWARM_DELAY);
        prewarm(&app);
    });
}

fn prewarm(app: &AppHandle) {
    static PREWARMING: Mutex<()> = Mutex::new(());

    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return;
    }
    let _one_at_a_time = PREWARMING.lock().unwrap_or_else(|p| p.into_inner());
    if is_open(app) {
        return;
    }
    let Ok(monitors) = app.available_monitors() else {
        return;
    };
    let wanted: Vec<_> = monitors
        .iter()
        .map(|monitor| (*monitor.position(), *monitor.size(), monitor.scale_factor()))
        .collect();

    let stale: Vec<Spare> = {
        let state = app.state::<SpareState>();
        let mut spares = state.lock();
        let (keep, stale) = std::mem::take(&mut *spares).into_iter().partition(|spare| {
            wanted
                .iter()
                .any(|&(position, size, _)| (spare.position, spare.size) == (position, size))
        });
        *spares = keep;
        stale
    };
    for spare in stale {
        if let Some(window) = app.get_webview_window(&spare.label) {
            let _ = window.destroy();
        }
    }

    for (position, size, scale) in wanted {
        let have = app
            .state::<SpareState>()
            .lock()
            .iter()
            .any(|spare| spare.position == position && spare.size == size);
        if have {
            continue;
        }
        let label = next_label();
        match create_window(app, &label, position, size, scale) {
            Ok(_) => app.state::<SpareState>().lock().push(Spare {
                label,
                position,
                size,
            }),
            Err(err) => eprintln!("Grab-it: could not prepare the capture overlay: {err}"),
        }
    }
}

pub fn is_open(app: &AppHandle) -> bool {
    app.try_state::<OverlayState>()
        .is_some_and(|state| !matches!(*state.lock(), Phase::Idle))
}

pub fn lists_windows() -> bool {
    #[cfg(target_os = "linux")]
    let hidden = crate::portal::is_wayland();
    #[cfg(not(target_os = "linux"))]
    let hidden = false;
    !hidden
}

pub fn begin(app: &AppHandle, chooser: bool) -> Option<u64> {
    app.state::<OverlayState>().lock().begin(chooser)
}

impl Session {
    fn region_shortcut(&self) -> bool {
        self.all_in_one && !self.restore_region
    }

    fn initial_region(&self, label: &str, last: &LastRegionState) -> Option<Rect> {
        if !self.restore_region {
            return None;
        }
        let frame = self.frames.get(label)?;
        let monitors: Vec<_> = self
            .frames
            .values()
            .map(|frame| frame.monitor.clone())
            .collect();
        last_region_on(
            last.lock().as_ref(),
            &frame.monitor,
            &monitors,
            frame.image.dimensions(),
        )
    }

    fn held_elsewhere(&self, label: &str) -> bool {
        self.holders.last().is_some_and(|holder| holder != label)
    }

    fn hold(&mut self, label: &str, held: bool) {
        self.holders.retain(|holder| holder != label);
        if held {
            self.holders.push(label.to_owned());
        }
    }

    fn mark_opaque(&mut self, label: &str) -> Result<bool, &'static str> {
        let frame = self
            .frames
            .get_mut(label)
            .ok_or("this window is not a capture overlay")?;
        Ok(!std::mem::replace(&mut frame.opaque, true))
    }
}

impl Phase {
    fn begin(&mut self, chooser: bool) -> Option<u64> {
        if !matches!(self, Self::Idle) {
            return None;
        }
        let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        *self = Self::Opening {
            id,
            chooser,
            since: Instant::now(),
        };
        Some(id)
    }

    fn stale_opening(&self, now: Instant) -> bool {
        matches!(self, Self::Opening { since, .. } if now.saturating_duration_since(*since) > STALE_OPENING)
    }

    fn take_chooser(&mut self) -> Option<Phase> {
        let chooser = match self {
            Self::Opening { chooser, .. } => *chooser,
            Self::Open(session) => session.all_in_one,
            Self::Idle => false,
        };
        chooser.then(|| std::mem::take(self))
    }

    fn opening(&self, claim: u64) -> bool {
        matches!(self, Self::Opening { id, .. } if *id == claim)
    }
}

const STALE_OPENING: Duration = Duration::from_secs(10);

fn abandoned(age: Duration, visible: &[bool]) -> bool {
    age > READY_TIMEOUT + Duration::from_secs(1) && !visible.contains(&true)
}

pub fn clear_stale(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<OverlayState>() else {
        return false;
    };
    let (id, age, labels) = {
        let mut phase = state.lock();
        if phase.stale_opening(Instant::now()) {
            eprintln!("Grab-it: let go of a capture whose screens never froze");
            *phase = Phase::Idle;
            return true;
        }
        let Phase::Open(session) = &*phase else {
            return false;
        };
        let labels: Vec<String> = session.frames.keys().cloned().collect();
        (session.id, session.opened.elapsed(), labels)
    };
    let visible: Vec<bool> = labels
        .iter()
        .map(|label| {
            app.get_webview_window(label)
                .is_some_and(|window| window.is_visible().unwrap_or(false))
        })
        .collect();
    if !abandoned(age, &visible) {
        return false;
    }
    eprintln!("Grab-it: closed a capture whose overlays were no longer on screen");
    take_session(app, |s| s.id == id, |_| false).is_some()
}

pub fn cancel_chooser(app: &AppHandle) -> bool {
    if release_tick_hold(app) {
        return true;
    }
    let state = app.state::<OverlayState>();
    let Some(previous) = state.lock().take_chooser() else {
        return false;
    };
    if let Phase::Open(session) = previous {
        dismiss(app, &session, true);
    }
    true
}

pub fn open(
    app: &AppHandle,
    mode: CaptureMode,
    intent: Intent,
    all_in_one: bool,
    restore_region: bool,
    choice: Option<Choice>,
    id: u64,
) -> Result<(), String> {
    if !app.state::<OverlayState>().lock().opening(id) {
        return Ok(());
    }
    let started = Instant::now();
    let listing = std::thread::spawn(move || {
        let listed = if lists_windows() {
            screen::desktop()
        } else {
            screen::Desktop::default()
        };
        trace(format_args!("windows listed in {:?}", started.elapsed()));
        listed
    });
    #[cfg(target_os = "windows")]
    let pointer = crate::pointer::snapshot().map(Box::new);
    #[cfg(target_os = "windows")]
    let (captured, freeze) = freeze_monitors(app);
    #[cfg(target_os = "macos")]
    let captured = screen::capture_monitors();
    #[cfg(target_os = "linux")]
    let captured = if crate::portal::is_wayland() {
        crate::portal::capture_monitors(app)
    } else {
        screen::capture_monitors()
    };
    let frames = match captured {
        Ok(frames) => frames,
        Err(err) => {
            let state = app.state::<OverlayState>();
            let mut phase = state.lock();
            if !phase.opening(id) {
                return Ok(());
            }
            *phase = Phase::Idle;
            return Err(err);
        }
    };
    #[cfg(not(target_os = "windows"))]
    let pointer = crate::pointer::snapshot().map(Box::new);
    trace(format_args!("monitors frozen in {:?}", started.elapsed()));
    let desktop = listing.join().unwrap_or_default();
    let placements = app.available_monitors().unwrap_or_default();

    let mut session = Session {
        id,
        mode,
        intent,
        all_in_one,
        restore_region,
        opened: Instant::now(),
        holders: Vec::new(),
        choice: choice.filter(|_| all_in_one),
        foreground: desktop.foreground,
        previous_app: desktop.active_app,
        frames: HashMap::new(),
        windows: desktop.windows,
        pointer,
        #[cfg(target_os = "windows")]
        freeze,
    };
    let mut spares = {
        let state = app.state::<OverlayState>();
        let phase = state.lock();
        if !phase.opening(id) {
            return Ok(());
        }
        std::mem::take(&mut *app.state::<SpareState>().lock())
    };
    let mut warm = Vec::new();
    let mut cold = Vec::new();
    let mut pointer_label = None;
    let cursor = app.cursor_position().ok().map(|p| (p.x, p.y));
    let available = app.available_monitors().unwrap_or_default();
    let frame_count = frames.len();
    for (monitor, image) in frames {
        let (position, size) = if cfg!(target_os = "windows") {
            physical_frame(&monitor)
        } else {
            placement_for(&monitor, &placements)
        };
        let spare = spares
            .iter()
            .position(|spare| spare.position == position && spare.size == size)
            .map(|at| spares.swap_remove(at))
            .and_then(|spare| app.get_webview_window(&spare.label));
        let label = match spare {
            Some(window) => {
                let label = window.label().to_owned();
                warm.push(window);
                label
            }
            None => {
                let label = next_label();
                let scale = placement_scale(&monitor, &placements);
                cold.push((label.clone(), position, size, scale));
                label
            }
        };
        if pointer_label.is_none()
            && crate::record_bar::pointer_on_with(app, &monitor, cursor, &available)
        {
            pointer_label = Some(label.clone());
        }
        let image = Arc::new(image);
        session.frames.insert(
            label,
            Frame {
                monitor,
                encoded: encode_later(&image, started),
                image,
                responded: false,
                opaque: false,
            },
        );
    }
    {
        let state = app.state::<OverlayState>();
        let mut phase = state.lock();
        if !phase.opening(id) {
            drop(phase);
            for window in warm {
                let _ = window.destroy();
            }
            for spare in spares {
                if let Some(window) = app.get_webview_window(&spare.label) {
                    let _ = window.destroy();
                }
            }
            prewarm_later(app);
            return Ok(());
        }
        *phase = Phase::Open(session);
    }

    for spare in spares {
        if let Some(window) = app.get_webview_window(&spare.label) {
            let _ = window.destroy();
        }
    }

    let shown = (|| -> tauri::Result<()> {
        let under_pointer = |label: &str| pointer_label.as_deref() == Some(label);
        let mut last = None;
        for window in &warm {
            if INSTANT {
                if under_pointer(window.label()) {
                    last = Some(window.clone());
                } else {
                    reveal(window)?;
                }
            }
            window.emit_to(window.label(), START_EVENT, ())?;
        }
        for (label, position, size, scale) in &cold {
            let window = create_window(app, label, *position, *size, *scale)?;
            if !matches!(&*app.state::<OverlayState>().lock(), Phase::Open(session) if session.id == id)
            {
                let _ = window.destroy();
                continue;
            }
            if INSTANT {
                if under_pointer(label) {
                    last = Some(window);
                } else {
                    reveal(&window)?;
                }
            }
        }
        if let Some(window) = last {
            reveal(&window)?;
        }
        Ok(())
    })();
    if let Err(err) = shown {
        if take_session(app, |s| s.id == id, |_| true).is_none() {
            return Ok(());
        }
        return Err(format!("could not show the capture overlay: {err}"));
    }

    trace(format_args!("overlay requested in {:?}", started.elapsed()));

    if frame_count > 1 {
        follow_pointer(app, id);
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(READY_TIMEOUT);
        settle(&app, id);
    });
    Ok(())
}

#[cfg(all(target_os = "windows", not(feature = "e2e")))]
#[allow(clippy::type_complexity)]
fn freeze_monitors(
    app: &AppHandle,
) -> (
    Result<Vec<(MonitorInfo, RgbaImage)>, String>,
    Option<crate::freeze::Freeze>,
) {
    match crate::freeze::capture_monitors(app) {
        Ok((frames, freeze)) => (Ok(frames), Some(freeze)),
        Err(err) => {
            eprintln!("Grab-it: could not show the frozen screen: {err}");
            (screen::capture_monitors(), None)
        }
    }
}

#[cfg(all(target_os = "windows", feature = "e2e"))]
#[allow(clippy::type_complexity)]
fn freeze_monitors(
    _app: &AppHandle,
) -> (
    Result<Vec<(MonitorInfo, RgbaImage)>, String>,
    Option<crate::freeze::Freeze>,
) {
    let _ = crate::freeze::capture_monitors;
    (screen::capture_monitors(), None)
}

#[cfg(target_os = "macos")]
const FOLLOW_INTERVAL: Duration = Duration::from_millis(16);

#[cfg(target_os = "macos")]
fn follow_pointer(app: &AppHandle, id: u64) {
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(FOLLOW_INTERVAL);
            let labels: Vec<String> = match &*app.state::<OverlayState>().lock() {
                Phase::Open(session) if session.id == id => {
                    session.frames.keys().cloned().collect()
                }
                _ => return,
            };
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || {
                let windows: Vec<WebviewWindow> = labels
                    .iter()
                    .filter_map(|label| handle.get_webview_window(label))
                    .collect();
                crate::panel::focus_under_pointer(&windows);
            });
        }
    });
}

#[cfg(not(target_os = "macos"))]
fn follow_pointer(_app: &AppHandle, _id: u64) {}

pub(crate) fn trace(message: std::fmt::Arguments<'_>) {
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("GRAB_IT_TRACE_OVERLAY").is_some()) {
        eprintln!("Grab-it overlay: {message}");
    }
}

fn encode_later(image: &Arc<RgbaImage>, started: Instant) -> Encoded {
    let encoded = Encoded::default();
    let (image, out) = (Arc::clone(image), Arc::clone(&encoded));
    std::thread::spawn(move || {
        let _ = out.set(encode_for_page(&image));
        trace(format_args!(
            "frozen image encoded in {:?}",
            started.elapsed()
        ));
    });
    encoded
}

pub fn encode_for_page(image: &RgbaImage) -> Result<Vec<u8>, String> {
    if cfg!(target_os = "macos") && !bench_switch("png") {
        encode_bmp(image)
    } else {
        encode_png(image)
    }
}

fn encode_bmp(image: &RgbaImage) -> Result<Vec<u8>, String> {
    const FILE_HEADER: u32 = 14;
    const INFO_HEADER: u32 = 40;
    const OFFSET: u32 = FILE_HEADER + INFO_HEADER;
    const BI_RGB: u32 = 0;

    let (width, height) = image.dimensions();
    let too_large = || "the screen is too large to send to the overlay".to_string();
    let pixel_bytes = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(too_large)?;
    let pixels = image.as_raw().get(..pixel_bytes).ok_or_else(too_large)?;
    let data_size = u32::try_from(pixels.len()).map_err(|_| too_large())?;
    let file_size = data_size.checked_add(OFFSET).ok_or_else(too_large)?;
    let width = i32::try_from(width).map_err(|_| too_large())?;
    let height = i32::try_from(height)
        .map_err(|_| too_large())?
        .wrapping_neg();

    let mut bmp = Vec::with_capacity(file_size as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&file_size.to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&OFFSET.to_le_bytes());
    bmp.extend_from_slice(&INFO_HEADER.to_le_bytes());
    bmp.extend_from_slice(&width.to_le_bytes());
    bmp.extend_from_slice(&height.to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&32u16.to_le_bytes());
    bmp.extend_from_slice(&BI_RGB.to_le_bytes());
    bmp.extend_from_slice(&data_size.to_le_bytes());
    bmp.extend_from_slice(&2835u32.to_le_bytes());
    bmp.extend_from_slice(&2835u32.to_le_bytes());
    bmp.extend_from_slice(&[0; 8]);
    debug_assert_eq!(bmp.len(), OFFSET as usize);

    bmp.resize(file_size as usize, 0);
    let (src_chunks, src_tail) = pixels.as_chunks::<4>();
    let (dst_chunks, dst_tail) = bmp[OFFSET as usize..].as_chunks_mut::<4>();
    debug_assert!(src_tail.is_empty() && dst_tail.is_empty());
    for (dst, &[r, g, b, a]) in dst_chunks.iter_mut().zip(src_chunks) {
        *dst = [b, g, r, a];
    }
    Ok(bmp)
}

fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    capture::encode_png_fast(image).map_err(|err| err.to_string())
}

pub(crate) const TITLE: &str = "Grab-it capture";

const READY_TIMEOUT: Duration = Duration::from_millis(if cfg!(target_os = "windows") {
    4000
} else {
    1500
});

fn reveal(window: &WebviewWindow) -> tauri::Result<()> {
    if !window.is_visible()? {
        #[cfg(target_os = "macos")]
        set_window_opaque(window, false)?;
        #[cfg(target_os = "linux")]
        crate::x11_focus::ask(window)?;
        window.show()?;
        #[cfg(target_os = "macos")]
        crate::panel::focus(window)?;
        #[cfg(not(target_os = "macos"))]
        window.set_focus()?;
    }
    Ok(())
}

fn settle(app: &AppHandle, id: u64) {
    if INSTANT || cfg!(target_os = "windows") {
        let has_stalled = |session: &Session| {
            session.id == id && session.frames.values().any(|frame| !frame.responded)
        };
        if take_session(app, has_stalled, |_| true).is_some() {
            actions::report_failure(app, "The capture overlay did not respond. Try again.");
        }
        return;
    }
    let labels: Vec<String> = {
        let state = app.state::<OverlayState>();
        let phase = state.lock();
        match &*phase {
            Phase::Open(session) if session.id == id => session.frames.keys().cloned().collect(),
            _ => return,
        }
    };
    for label in labels {
        if let Some(window) = app.get_webview_window(&label) {
            let _ = reveal(&window);
        }
    }
}

pub(crate) fn placement_for(
    monitor: &MonitorInfo,
    placements: &[tauri::Monitor],
) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    match placement_monitor(monitor, placements) {
        Some(m) => (*m.position(), *m.size()),
        None => physical_frame(monitor),
    }
}

fn physical_frame(monitor: &MonitorInfo) -> (PhysicalPosition<i32>, PhysicalSize<u32>) {
    (
        PhysicalPosition::new(monitor.x, monitor.y),
        PhysicalSize::new(monitor.width, monitor.height),
    )
}

fn placement_scale(monitor: &MonitorInfo, placements: &[tauri::Monitor]) -> f64 {
    placement_monitor(monitor, placements)
        .or_else(|| placements.first().filter(|_| cfg!(target_os = "linux")))
        .map_or(1.0, tauri::Monitor::scale_factor)
}

pub(crate) fn placement_monitor<'a>(
    monitor: &MonitorInfo,
    placements: &'a [tauri::Monitor],
) -> Option<&'a tauri::Monitor> {
    let by_name = placements
        .iter()
        .find(|m| m.name().is_some_and(|name| *name == monitor.name));
    let by_position = || {
        let spots: Vec<_> = placements
            .iter()
            .map(|m| (*m.position(), m.scale_factor()))
            .collect();
        spot_at((monitor.x, monitor.y), &spots, cfg!(target_os = "macos"))
            .map(|found| &placements[found])
    };
    by_name.or_else(by_position)
}

fn spot_at(
    (x, y): (i32, i32),
    spots: &[(PhysicalPosition<i32>, f64)],
    in_points: bool,
) -> Option<usize> {
    let pixels = || spots.iter().position(|(at, _)| (at.x, at.y) == (x, y));
    let points = || {
        spots.iter().position(|(at, scale)| {
            let point = |pixel: i32| (f64::from(pixel) / scale).round() as i32;
            (point(at.x), point(at.y)) == (x, y)
        })
    };
    if in_points {
        points().or_else(pixels)
    } else {
        pixels().or_else(points)
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn logical_frame(
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale: f64,
) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    (
        LogicalPosition::new(f64::from(position.x) / scale, f64::from(position.y) / scale),
        LogicalSize::new(
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        ),
    )
}

pub(crate) fn place_window(
    window: &WebviewWindow,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale: f64,
) -> tauri::Result<()> {
    #[cfg(target_os = "windows")]
    window.set_position(position)?;
    #[cfg(target_os = "macos")]
    let (position, size) = logical_frame(position, size, scale);
    #[cfg(not(target_os = "macos"))]
    let _ = scale;
    window.set_size(size)?;
    window.set_position(position)
}

fn create_window(
    app: &AppHandle,
    label: &str,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale: f64,
) -> tauri::Result<WebviewWindow> {
    let page = with_bench_flag(PAGE, bench_config().is_some());
    let builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .e2e_browser_args()
        .title(TITLE)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false)
        .focused(true)
        .accept_first_mouse(true);
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let builder = builder.transparent(true).focused(false);
    let builder = crate::webcam::allow_camera(builder);
    let window = builder.build()?;
    #[cfg(target_os = "windows")]
    if let Ok(hwnd) = window.hwnd() {
        crate::freeze::without_transitions(hwnd.0);
    }
    if let Err(err) = crate::webcam::enable_media_streams(&window) {
        eprintln!("Grab-it: could not let the overlay list the cameras: {err}");
    }
    #[cfg(target_os = "macos")]
    crate::panel::make_panel(&window)?;
    #[cfg(target_os = "macos")]
    raise_above_everything(&window)?;
    #[cfg(target_os = "macos")]
    if !bench_switch("cap60") {
        render_at_display_rate(&window)?;
    }
    place_window(&window, position, size, scale)?;
    #[cfg(target_os = "linux")]
    cover_monitor(&window, size, scale)?;
    #[cfg(target_os = "linux")]
    crate::portal::cover_monitor_at(&window, position.to_logical(scale))?;

    let app = app.clone();
    let label = label.to_owned();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            forget(&app, &label);
        }
    });
    Ok(window)
}

#[cfg(target_os = "linux")]
fn cover_monitor(window: &WebviewWindow, size: PhysicalSize<u32>, scale: f64) -> tauri::Result<()> {
    use gtk::prelude::{GtkWindowExt, WidgetExt};

    let target = window.clone();
    let size = size.to_logical::<i32>(scale);
    window.run_on_main_thread(move || {
        if let Ok(window) = target.gtk_window() {
            window.set_size_request(size.width, size.height);
            window.set_resizable(false);
            window.fullscreen();
        }
    })
}

#[cfg(target_os = "linux")]
pub(crate) fn is_overlay(label: &str) -> bool {
    label.starts_with(LABEL_PREFIX)
}

#[cfg(target_os = "linux")]
pub(crate) fn page_ended(app: &AppHandle, label: &str) {
    if take_session(app, |s| s.frames.contains_key(label), |_| true).is_some() {
        actions::report_failure(app, "The capture overlay stopped working. Try again.");
    }
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.destroy();
    }
}

fn forget(app: &AppHandle, label: &str) {
    app.state::<SpareState>()
        .lock()
        .retain(|spare| spare.label != label);
    let _ = take_session(app, |s| s.frames.contains_key(label), |_| true);
}

#[cfg(target_os = "macos")]
fn raise_above_everything(window: &WebviewWindow) -> tauri::Result<()> {
    const SCREEN_SAVER_LEVEL: isize = 1000;
    const ALL_SPACES: usize = 1 | (1 << 8);

    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(ns_window) = target.ns_window() else {
            return;
        };
        let ns_window = ns_window.cast::<objc2::runtime::AnyObject>();
        if ns_window.is_null() {
            return;
        }
        unsafe {
            let _: () = objc2::msg_send![ns_window, setLevel: SCREEN_SAVER_LEVEL];
            let _: () = objc2::msg_send![ns_window, setCollectionBehavior: ALL_SPACES];
        }
    })
}

#[cfg(target_os = "macos")]
fn render_at_display_rate(window: &WebviewWindow) -> tauri::Result<()> {
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSString;

    const FEATURE: &str = "PreferPageRenderingUpdatesNear60FPSEnabled";

    window.with_webview(|webview| {
        let web_view = webview.inner().cast::<AnyObject>();
        if web_view.is_null() {
            return;
        }
        let Some(class) = AnyClass::get(c"WKPreferences") else {
            return;
        };
        let wanted = NSString::from_str(FEATURE);
        unsafe {
            let has: Bool = objc2::msg_send![class, respondsToSelector: objc2::sel!(_features)];
            if !has.as_bool() {
                return;
            }
            let configuration: *mut AnyObject = objc2::msg_send![web_view, configuration];
            if configuration.is_null() {
                return;
            }
            let preferences: *mut AnyObject = objc2::msg_send![configuration, preferences];
            if preferences.is_null() {
                return;
            }
            let can_set: Bool = objc2::msg_send![
                preferences,
                respondsToSelector: objc2::sel!(_setEnabled:forFeature:)
            ];
            if !can_set.as_bool() {
                return;
            }
            let features: *mut AnyObject = objc2::msg_send![class, _features];
            if features.is_null() {
                return;
            }
            let count: usize = objc2::msg_send![features, count];
            for index in 0..count {
                let feature: *mut AnyObject = objc2::msg_send![features, objectAtIndex: index];
                let key: *mut AnyObject = objc2::msg_send![feature, key];
                if key.is_null() {
                    continue;
                }
                let same: Bool = objc2::msg_send![key, isEqualToString: &*wanted];
                if same.as_bool() {
                    let _: () = objc2::msg_send![
                        preferences,
                        _setEnabled: Bool::NO,
                        forFeature: feature
                    ];
                    return;
                }
            }
        }
    })
}

fn give_back_focus(app: &AppHandle, session: &Session) {
    #[cfg(target_os = "macos")]
    if let Some(pid) = session.previous_app {
        crate::panel::reactivate(app, pid);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, session);
}

fn take_session(
    app: &AppHandle,
    matches: impl FnOnce(&Session) -> bool,
    give_back: impl FnOnce(&Session) -> bool,
) -> Option<Session> {
    let session = take_open_session(app, matches)?;
    dismiss(app, &session, give_back(&session));
    Some(session)
}

fn take_open_session(app: &AppHandle, matches: impl FnOnce(&Session) -> bool) -> Option<Session> {
    let state = app.state::<OverlayState>();
    let mut phase = state.lock();
    match std::mem::take(&mut *phase) {
        Phase::Open(session) if matches(&session) => Some(session),
        other => {
            *phase = other;
            None
        }
    }
}

const TICK_HOLD: Duration = Duration::from_millis(1300);

fn holds_for_tick(
    tick: bool,
    all_in_one: bool,
    intent: Intent,
    delay: Option<Duration>,
    editor: bool,
) -> bool {
    tick && all_in_one
        && delay.is_none()
        && !editor
        && matches!(intent, Intent::Capture | Intent::Text | Intent::Colour)
}

struct TickHold<T> {
    next: u64,
    held: Option<(u64, T)>,
}

impl<T> TickHold<T> {
    const fn new() -> Self {
        Self {
            next: 0,
            held: None,
        }
    }

    fn hold(&mut self, item: T) -> (u64, Option<T>) {
        self.next += 1;
        let before = self.held.replace((self.next, item)).map(|(_, item)| item);
        (self.next, before)
    }

    fn release(&mut self) -> Option<T> {
        self.held.take().map(|(_, item)| item)
    }

    fn release_if(&mut self, id: u64) -> Option<T> {
        match &self.held {
            Some((held, _)) if *held == id => self.release(),
            _ => None,
        }
    }
}

static TICK_HELD: Mutex<TickHold<(Session, bool)>> = Mutex::new(TickHold::new());

fn tick_held() -> std::sync::MutexGuard<'static, TickHold<(Session, bool)>> {
    TICK_HELD.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) const OFF_SCREEN_WAIT: Duration = Duration::from_millis(50);

pub(crate) fn release_tick_hold(app: &AppHandle) -> bool {
    let released = tick_held().release();
    match released {
        Some((session, _)) => {
            for label in session.frames.keys() {
                if let Some(window) = app.get_webview_window(label) {
                    let _ = window.hide();
                }
            }
            dismiss(app, &session, false);
            true
        }
        None => false,
    }
}

fn dismiss_after_tick(app: AppHandle, session: Session, give_back: bool) {
    let (id, before) = tick_held().hold((session, give_back));
    if let Some((before, _)) = before {
        dismiss(&app, &before, false);
    }
    std::thread::spawn(move || {
        std::thread::sleep(TICK_HOLD);
        let main = app.clone();
        let _ = main.run_on_main_thread(move || {
            let released = tick_held().release_if(id);
            if let Some((session, give_back)) = released {
                dismiss(&app, &session, give_back);
            }
        });
    });
}

fn dismiss(app: &AppHandle, session: &Session, give_back: bool) {
    crate::audio::stop_setup_level();
    if give_back {
        give_back_focus(app, session);
    }
    #[cfg(target_os = "windows")]
    if let Some(freeze) = &session.freeze {
        freeze.close();
    }
    for (label, frame) in &session.frames {
        #[cfg(not(target_os = "macos"))]
        let _ = frame;
        if let Some(window) = app.get_webview_window(label) {
            #[cfg(target_os = "macos")]
            if frame.opaque {
                let _ = window.hide();
                let _ = set_window_opaque(&window, false);
            }
            let _ = window.destroy();
        }
    }
    prewarm_later(app);
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OverlayWindow {
    pub id: u32,
    pub title: String,
    pub app_name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OverlayInfo {
    pub mode: CaptureMode,
    pub intent: Intent,
    pub all_in_one: bool,
    pub region_shortcut: bool,
    pub choice: Option<Choice>,
    pub monitor_width: u32,
    pub monitor_height: u32,
    pub image_width: u32,
    pub windows: Vec<OverlayWindow>,
    pub lists_windows: bool,
    pub top_inset: f64,
    pub last_region: Option<Rect>,
    pub pointer_here: bool,
    pub bar_centre: Option<crate::record_bar::CssPoint>,
    pub monitor_name: String,
    pub scroll_by_hand: bool,
    pub held_elsewhere: bool,
    pub toolbar_tick: bool,
    pub copy_to_clipboard: bool,
}

pub fn last_region_on(
    last: Option<&LastRegion>,
    monitor: &MonitorInfo,
    monitors: &[MonitorInfo],
    image_size: (u32, u32),
) -> Option<Rect> {
    let last = last?;
    let found = find_monitor(&last.monitor, monitors)?;
    if found.index != monitor.index || found.name != monitor.name {
        return None;
    }
    let clipped = capture::clip_rect(last.rect, image_size)?;
    (clipped == last.rect).then_some(clipped)
}

const MIN_VISIBLE: u32 = if cfg!(target_os = "macos") { 16 } else { 1 };

fn shows_enough(visible: Rect, whole: Rect, min: u32) -> bool {
    visible == whole || (visible.width >= min && visible.height >= min)
}

pub fn windows_on_monitor(monitor: &MonitorInfo, windows: &[WindowInfo]) -> Vec<OverlayWindow> {
    let bounds = Rect {
        x: 0,
        y: 0,
        width: monitor.width,
        height: monitor.height,
    };
    windows
        .iter()
        .filter_map(|window| {
            let relative = Rect {
                x: window.rect.x - monitor.x,
                y: window.rect.y - monitor.y,
                ..window.rect
            };
            let visible = capture::clip_rect(relative, (bounds.width, bounds.height))?;
            if !shows_enough(visible, relative, MIN_VISIBLE) {
                return None;
            }
            Some(OverlayWindow {
                id: window.id,
                title: window.title.clone(),
                app_name: window.app_name.clone(),
                x: relative.x,
                y: relative.y,
                width: relative.width,
                height: relative.height,
            })
        })
        .collect()
}

pub fn monitor_to_image_rect(rect: Rect, monitor: &MonitorInfo, image_size: (u32, u32)) -> Rect {
    let sx = if monitor.width > 0 {
        f64::from(image_size.0) / f64::from(monitor.width)
    } else {
        1.0
    };
    let sy = if monitor.height > 0 {
        f64::from(image_size.1) / f64::from(monitor.height)
    } else {
        1.0
    };
    Rect {
        x: (f64::from(rect.x) * sx).round() as i32,
        y: (f64::from(rect.y) * sy).round() as i32,
        width: (f64::from(rect.width) * sx).round() as u32,
        height: (f64::from(rect.height) * sy).round() as u32,
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Selection {
    #[serde(rename_all = "camelCase")]
    Region {
        rect: CssRect,
        viewport_width: f64,
        #[serde(default)]
        window_id: Option<u32>,
    },
    Window {
        id: u32,
    },
    #[serde(rename_all = "camelCase")]
    Point {
        x: f64,
        y: f64,
        viewport_width: f64,
    },
    Screen,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub intent: Option<Intent>,
    pub mode: Option<CaptureMode>,
    pub delay_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_by_hand: Option<bool>,
}

const MAX_DELAY_SECONDS: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Resolved {
    intent: Intent,
    mode: CaptureMode,
    delay: Option<Duration>,
}

fn resolve(
    all_in_one: bool,
    intent: Intent,
    mode: CaptureMode,
    choice: Option<Choice>,
) -> Resolved {
    let choice = choice.filter(|_| all_in_one).unwrap_or_default();
    let intent = choice.intent.unwrap_or(intent);
    let mode = choice.mode.unwrap_or(mode);
    let delay = choice
        .delay_seconds
        .filter(|seconds| *seconds > 0 && intent == Intent::Capture)
        .map(|seconds| Duration::from_secs(seconds.min(MAX_DELAY_SECONDS)));
    Resolved {
        intent,
        mode,
        delay,
    }
}

fn opens_editor(
    intent: Intent,
    delay: Option<Duration>,
    selection: &Selection,
    after_capture: AfterCapture,
) -> bool {
    let screenshot = match selection {
        Selection::Screen => true,
        Selection::Point { .. } => false,
        Selection::Region { .. } | Selection::Window { .. } => intent == Intent::Capture,
    };
    screenshot && delay.is_none() && after_capture == AfterCapture::Editor
}

fn stitch_parts(
    parts: &[(MonitorInfo, Arc<RgbaImage>)],
) -> Result<(RgbaImage, Option<f64>), String> {
    let tiles: Vec<capture::Tile<'_>> = parts
        .iter()
        .map(|(monitor, image)| capture::Tile {
            x: monitor.x,
            y: monitor.y,
            width: monitor.width,
            height: monitor.height,
            image: image.as_ref(),
        })
        .collect();
    let image = capture::stitch(&tiles).ok_or("no monitors found")?;
    let scale = capture::stitched_scale(parts.iter().map(|(monitor, _)| monitor.scale_factor));
    Ok((image, scale))
}

pub fn css_to_image_point(
    x: f64,
    y: f64,
    scale: f64,
    image_size: (u32, u32),
) -> Option<(u32, u32)> {
    if !(scale.is_finite() && scale > 0.0 && x.is_finite() && y.is_finite()) {
        return None;
    }
    if image_size.0 == 0 || image_size.1 == 0 {
        return None;
    }
    let clamp =
        |value: f64, size: u32| (value * scale).floor().clamp(0.0, f64::from(size - 1)) as u32;
    Some((clamp(x, image_size.0), clamp(y, image_size.1)))
}

#[tauri::command]
#[specta::specta]
pub fn overlay_info(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, OverlayState>,
    last: State<'_, LastRegionState>,
) -> Option<OverlayInfo> {
    let scroll_by_hand = remembered_scroll_by_hand(&app);
    let (toolbar_tick, copy_to_clipboard) = app
        .try_state::<crate::commands::SettingsState>()
        .map_or((false, true), |state| {
            let settings = crate::commands::lock(&state);
            let preferences = &settings.get().preferences;
            (preferences.toolbar_tick, preferences.copy_to_clipboard)
        });
    let (
        mode,
        intent,
        all_in_one,
        region_shortcut,
        choice,
        monitor,
        image_width,
        windows,
        last_region,
        held_elsewhere,
    ) = {
        let mut guard = state.lock();
        let Phase::Open(session) = &mut *guard else {
            return None;
        };
        let region_shortcut = session.region_shortcut();
        let frame = session.frames.get_mut(window.label())?;
        if INSTANT {
            frame.responded = true;
        }
        let monitor = frame.monitor.clone();
        let image_width = frame.image.width();
        let windows = windows_on_monitor(&monitor, &session.windows);
        let last_region = session.initial_region(window.label(), &last);
        let held_elsewhere = session.held_elsewhere(window.label());
        (
            session.mode,
            session.intent,
            session.all_in_one,
            region_shortcut,
            session.choice,
            monitor,
            image_width,
            windows,
            last_region,
            held_elsewhere,
        )
    };
    let (pointer_here, bar_centre) = crate::record_bar::overlay_placement(&app, &monitor);
    Some(OverlayInfo {
        mode,
        intent,
        all_in_one,
        region_shortcut,
        choice,
        monitor_width: monitor.width,
        monitor_height: monitor.height,
        image_width,
        windows,
        lists_windows: lists_windows(),
        top_inset: top_inset(&window),
        pointer_here,
        bar_centre,
        monitor_name: monitor.name,
        last_region,
        scroll_by_hand,
        held_elsewhere,
        toolbar_tick,
        copy_to_clipboard,
    })
}

fn remembered_scroll_by_hand(app: &AppHandle) -> bool {
    app.try_state::<crate::commands::SettingsState>()
        .is_some_and(|state| crate::commands::lock(&state).get().scroll_by_hand)
}

fn top_inset(window: &WebviewWindow) -> f64 {
    let Ok(Some(monitor)) = window.current_monitor() else {
        return 0.0;
    };
    let height = f64::from(monitor.size().height);
    if height <= 0.0 {
        return 0.0;
    }
    let menu_bar = f64::from((monitor.work_area().position.y - monitor.position().y).max(0));
    let notch = notch_height(window) * monitor.scale_factor();
    (menu_bar.max(notch) / height).clamp(0.0, 0.2)
}

#[cfg(target_os = "macos")]
fn notch_height(window: &WebviewWindow) -> f64 {
    use objc2::{
        Encode, Encoding,
        runtime::{AnyObject, Bool},
    };

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct EdgeInsets {
        top: f64,
        left: f64,
        bottom: f64,
        right: f64,
    }
    unsafe impl Encode for EdgeInsets {
        const ENCODING: Encoding = Encoding::Struct(
            "NSEdgeInsets",
            &[
                Encoding::Double,
                Encoding::Double,
                Encoding::Double,
                Encoding::Double,
            ],
        );
    }

    let Ok(ns_window) = window.ns_window() else {
        return 0.0;
    };
    let ns_window = ns_window.cast::<AnyObject>();
    if ns_window.is_null() {
        return 0.0;
    }
    unsafe {
        let screen: *mut AnyObject = objc2::msg_send![ns_window, screen];
        if screen.is_null() {
            return 0.0;
        }
        let has: Bool = objc2::msg_send![screen, respondsToSelector: objc2::sel!(safeAreaInsets)];
        if !has.as_bool() {
            return 0.0;
        }
        let insets: EdgeInsets = objc2::msg_send![screen, safeAreaInsets];
        if insets.top.is_finite() {
            insets.top.max(0.0)
        } else {
            0.0
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn notch_height(_window: &WebviewWindow) -> f64 {
    0.0
}

#[tauri::command(async)]
pub fn overlay_image(
    window: WebviewWindow,
    state: State<'_, OverlayState>,
) -> Result<tauri::ipc::Response, String> {
    let encoded = {
        let guard = state.lock();
        let Phase::Open(session) = &*guard else {
            return Err("no capture in progress".into());
        };
        let frame = session
            .frames
            .get(window.label())
            .ok_or("this window is not a capture overlay")?;
        Arc::clone(&frame.encoded)
    };
    let encoded = encoded.wait().clone()?;
    Ok(tauri::ipc::Response::new(encoded))
}

#[tauri::command]
#[specta::specta]
pub fn overlay_ready(window: WebviewWindow, state: State<'_, OverlayState>) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows_overlay_ready(window, &state)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let current = matches!(
            &*state.lock(),
            Phase::Open(session) if session.frames.contains_key(window.label())
        );
        if !current {
            return Err("no capture in progress".into());
        }
        reveal(&window).map_err(|err| err.to_string())
    }
}

#[cfg(target_os = "windows")]
fn windows_overlay_ready(window: WebviewWindow, state: &OverlayState) -> Result<(), String> {
    let id = {
        let mut phase = state.lock();
        let Phase::Open(session) = &mut *phase else {
            return Err("no capture in progress".into());
        };
        let frame = session
            .frames
            .get_mut(window.label())
            .ok_or("this window is not a capture overlay")?;
        if std::mem::replace(&mut frame.responded, true)
            || !session.frames.values().all(|frame| frame.responded)
        {
            return Ok(());
        }
        session.id
    };
    let app = window.app_handle().clone();
    window
        .run_on_main_thread(move || {
            if let Err(err) = reveal_windows_overlays(&app, id)
                && take_session(&app, |s| s.id == id, |_| true).is_some()
            {
                eprintln!("Grab-it: could not show the capture overlays: {err}");
                actions::report_failure(&app, "The capture overlay could not open. Try again.");
            }
        })
        .map_err(|err| err.to_string())
}

#[cfg(target_os = "windows")]
fn reveal_windows_overlays(app: &AppHandle, id: u64) -> Result<(), String> {
    let (monitors, order) = {
        let state = app.state::<OverlayState>();
        let phase = state.lock();
        let Phase::Open(session) = &*phase else {
            return Ok(());
        };
        if session.id != id {
            return Ok(());
        }
        let monitors = session
            .frames
            .iter()
            .map(|(label, frame)| (label.clone(), frame.monitor.clone()))
            .collect::<Vec<_>>();
        (
            monitors,
            session.freeze.as_ref().map(crate::freeze::Freeze::order),
        )
    };
    let cursor = app.cursor_position().ok();
    let mut windows = Vec::with_capacity(monitors.len());
    for (label, monitor) in monitors {
        let window = app
            .get_webview_window(&label)
            .ok_or("capture overlay closed")?;
        fit_windows_overlay(&window, &monitor)?;
        windows.push((window, monitor));
    }
    let focus = cursor
        .and_then(|p| {
            windows.iter().position(|(_, monitor)| {
                screen::monitor_at(std::slice::from_ref(monitor), p.x, p.y).is_some()
            })
        })
        .or_else(|| windows.iter().position(|(_, monitor)| monitor.is_primary));
    for (window, _) in &windows {
        window.show().map_err(|err| err.to_string())?;
    }
    if let Some((window, _)) = windows.get(focus.unwrap_or(0)) {
        window.set_focus().map_err(|err| err.to_string())?;
    }
    if let Some(order) = order {
        for (window, monitor) in &windows {
            if let Ok(hwnd) = window.hwnd() {
                order.keep_under(monitor.index, hwnd.0);
            }
        }
    }
    for (window, _) in &windows {
        window
            .emit_to(window.label(), REVEALED_EVENT, ())
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn fit_windows_overlay(window: &WebviewWindow, monitor: &MonitorInfo) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos},
    };

    let (position, size) = physical_frame(monitor);
    let bounds = || {
        window
            .inner_position()
            .and_then(|position| window.inner_size().map(|size| (position, size)))
            .map_err(|err| err.to_string())
    };
    let mut actual = bounds()?;
    trace(format_args!(
        "{} bounds {actual:?}, expected {:?}",
        window.label(),
        (position, size)
    ));
    if actual == (position, size) {
        return Ok(());
    }
    let hwnd = window.hwnd().map_err(|err| err.to_string())?;
    for _ in 0..2 {
        unsafe {
            SetWindowPos(
                HWND(hwnd.0),
                None,
                position.x,
                position.y,
                size.width as i32,
                size.height as i32,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        }
        .map_err(|err| err.to_string())?;
        actual = bounds()?;
        if actual == (position, size) {
            return Ok(());
        }
    }
    Err(format!(
        "{} has bounds {actual:?}, expected {:?}",
        window.label(),
        (position, size)
    ))
}

#[tauri::command]
#[specta::specta]
pub fn overlay_choose(
    window: WebviewWindow,
    state: State<'_, OverlayState>,
    choice: Choice,
) -> Result<(), String> {
    let others: Vec<String> = {
        let mut guard = state.lock();
        let Phase::Open(session) = &mut *guard else {
            return Err("no capture in progress".into());
        };
        if !session.all_in_one {
            return Err("this overlay has no toolbar".into());
        }
        if !session.frames.contains_key(window.label()) {
            return Err("this window is not part of the current chooser".into());
        }
        session.choice = Some(choice);
        session
            .frames
            .keys()
            .filter(|label| *label != window.label())
            .cloned()
            .collect()
    };
    for label in others {
        if let Err(err) = window.emit_to(label.as_str(), CHOICE_EVENT, choice) {
            eprintln!("Grab-it: could not share the capture mode: {err}");
        }
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn overlay_hold(
    window: WebviewWindow,
    state: State<'_, OverlayState>,
    held: bool,
) -> Result<(), String> {
    {
        let mut guard = state.lock();
        let Phase::Open(session) = &mut *guard else {
            return Err("no capture in progress".into());
        };
        if !session.frames.contains_key(window.label()) {
            return Err("this window is not part of the current capture".into());
        }
        session.hold(window.label(), held);
    }
    if let Err(err) = window.emit(HOLD_EVENT, ()) {
        eprintln!("Grab-it: could not share the held area: {err}");
    }
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn overlay_held_elsewhere(window: WebviewWindow, state: State<'_, OverlayState>) -> bool {
    match &*state.lock() {
        Phase::Open(session) => session.held_elsewhere(window.label()),
        _ => false,
    }
}

#[tauri::command]
#[specta::specta]
pub fn overlay_confirm_elsewhere(
    window: WebviewWindow,
    state: State<'_, OverlayState>,
) -> Result<(), String> {
    match &*state.lock() {
        Phase::Open(session) if session.frames.contains_key(window.label()) => {}
        _ => return Err("no capture in progress".into()),
    }
    window
        .emit(CONFIRM_EVENT, ())
        .map_err(|err| format!("could not confirm on another monitor: {err}"))
}

#[tauri::command]
#[specta::specta]
pub fn overlay_cancel(app: AppHandle, window: WebviewWindow) {
    let _ = take_session(&app, |s| s.frames.contains_key(window.label()), |_| true);
}

pub const SCROLL_DOCS_URL: &str = "https://kerwincarpede.github.io/grab-it/capture/scrolling/";

#[tauri::command]
#[specta::specta]
pub fn overlay_scroll_docs(app: AppHandle, window: WebviewWindow) {
    use tauri_plugin_opener::OpenerExt;
    let _ = take_session(&app, |s| s.frames.contains_key(window.label()), |_| true);
    if let Err(err) = app.opener().open_url(SCROLL_DOCS_URL, None::<&str>) {
        eprintln!("Grab-it: could not open the scrolling capture docs: {err}");
    }
}

#[tauri::command]
#[specta::specta]
pub fn overlay_show_toolbar(
    window: WebviewWindow,
    state: State<'_, OverlayState>,
) -> Result<(), String> {
    let mut guard = state.lock();
    let Phase::Open(session) = &mut *guard else {
        return Err("no capture in progress".into());
    };
    if !session.frames.contains_key(window.label()) {
        return Err("this window is not a capture overlay".into());
    }
    if session.intent != Intent::Capture || session.mode != CaptureMode::Region {
        return Err("only a Region capture can show the toolbar".into());
    }
    session.all_in_one = true;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn overlay_finish(
    window: WebviewWindow,
    app: AppHandle,
    selection: Selection,
    choice: Option<Choice>,
) -> Result<(), String> {
    let (after_capture, tick) = {
        let state = app.state::<crate::commands::SettingsState>();
        let settings = crate::commands::lock(&state);
        let preferences = &settings.get().preferences;
        (preferences.after_capture, preferences.toolbar_tick)
    };
    let session = take_open_session(&app, |s| s.frames.contains_key(window.label()))
        .ok_or("no capture in progress")?;
    let (give_back, hold) = {
        let Resolved { intent, delay, .. } = resolve(
            session.all_in_one,
            session.intent,
            session.mode,
            choice.or(session.choice),
        );
        let editor = opens_editor(intent, delay, &selection, after_capture);
        (
            !editor,
            holds_for_tick(tick, session.all_in_one, intent, delay, editor),
        )
    };
    if !hold {
        dismiss(&app, &session, give_back);
    }
    let result = finish_session(&window, &app, &session, selection, choice);
    if hold {
        dismiss_after_tick(app, session, give_back);
    }
    result
}

fn finish_session(
    window: &WebviewWindow,
    app: &AppHandle,
    session: &Session,
    selection: Selection,
    choice: Option<Choice>,
) -> Result<(), String> {
    let app = app.clone();
    let frame = session
        .frames
        .get(window.label())
        .ok_or("this window is not a capture overlay")?;
    let scroll_by_hand = choice
        .or(session.choice)
        .and_then(|choice| choice.scroll_by_hand)
        .unwrap_or_else(|| remembered_scroll_by_hand(&app));
    let Resolved {
        intent,
        mode,
        delay,
    } = resolve(
        session.all_in_one,
        session.intent,
        session.mode,
        choice.or(session.choice),
    );

    if selection == Selection::Screen {
        if mode != CaptureMode::Screen {
            return Err("this overlay does not capture the screen".into());
        }
        if let Some(delay) = delay {
            actions::start_after(&app, actions::Action::Screen, delay);
            return Ok(());
        }
        if session.frames.is_empty() {
            return Err("no monitors found".into());
        }
        let parts: Vec<(MonitorInfo, Arc<RgbaImage>)> = session
            .frames
            .values()
            .map(|frame| (frame.monitor.clone(), Arc::clone(&frame.image)))
            .collect();
        let snapshot = session.pointer.clone();
        let foreground = session.foreground.clone();
        std::thread::spawn(move || {
            let (image, scale) = match stitch_parts(&parts) {
                Ok(result) => result,
                Err(err) => {
                    actions::report_failure(&app, &err);
                    return;
                }
            };
            let monitors: Vec<MonitorInfo> =
                parts.into_iter().map(|(monitor, _)| monitor).collect();
            let pointer = snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.place_on_desktop(&monitors, image.dimensions()));
            actions::finish(
                &app,
                &image,
                CaptureMode::Screen,
                &foreground,
                scale,
                pointer,
            );
        });
        return Ok(());
    }

    if matches!(intent, Intent::Record | Intent::Scroll) {
        let size = frame.image.dimensions();
        let mut app_name = None;
        let rect = match selection {
            Selection::Region {
                rect,
                viewport_width,
                window_id,
            } => {
                let scale =
                    capture::image_scale(size.0, viewport_width, frame.monitor.scale_factor);
                app_name = window_id.and_then(|id| {
                    session
                        .windows
                        .iter()
                        .find(|window| window.id == id)
                        .map(|window| window.app_name.clone())
                });
                capture::css_to_image_rect(rect, scale, size)
            }
            Selection::Window { id } => session.windows.iter().find(|w| w.id == id).and_then(|w| {
                app_name = Some(w.app_name.clone());
                let relative = Rect {
                    x: w.rect.x - frame.monitor.x,
                    y: w.rect.y - frame.monitor.y,
                    ..w.rect
                };
                capture::clip_rect(monitor_to_image_rect(relative, &frame.monitor, size), size)
            }),
            Selection::Point { .. } | Selection::Screen => None,
        }
        .ok_or("the selection is empty")?;
        let monitor = frame.monitor.clone();
        let foreground = session.foreground.clone();
        std::thread::spawn(move || {
            let result = if intent == Intent::Scroll {
                crate::scroll::start(&app, &monitor, rect, size, foreground, !scroll_by_hand)
            } else {
                crate::record::start(&app, &monitor, size, rect, app_name)
            };
            if let Err(err) = result {
                crate::scroll::report_start_failure(err, |message| {
                    actions::report_failure(&app, message)
                });
            }
        });
        return Ok(());
    }

    match selection {
        Selection::Point {
            x,
            y,
            viewport_width,
        } => {
            let scale = capture::image_scale(
                frame.image.width(),
                viewport_width,
                frame.monitor.scale_factor,
            );
            let (px, py) = css_to_image_point(x, y, scale, frame.image.dimensions())
                .ok_or("the click was outside the screen")?;
            let pixel = frame.image.get_pixel(px, py).0;
            let rgb = [pixel[0], pixel[1], pixel[2]];
            std::thread::spawn(move || actions::finish_colour(&app, rgb));
            Ok(())
        }
        Selection::Region {
            rect,
            viewport_width,
            ..
        } => {
            let scale = capture::image_scale(
                frame.image.width(),
                viewport_width,
                frame.monitor.scale_factor,
            );
            let pixels = capture::css_to_image_rect(rect, scale, frame.image.dimensions())
                .and_then(|rect| capture::clip_rect(rect, frame.image.dimensions()))
                .ok_or("the selection is empty")?;
            if intent == Intent::Capture {
                let region = LastRegion {
                    monitor: frame.monitor.clone(),
                    rect: pixels,
                };
                *app.state::<LastRegionState>().lock() = Some(region.clone());
                if let Some(delay) = delay {
                    crate::timer_bar::after(&app, delay, move |app| {
                        if timed_capture_blocked(app) {
                            return;
                        }
                        let foreground = screen::foreground();
                        match capture_region_now(&region) {
                            Ok((image, scale, pointer)) => actions::finish(
                                app,
                                &image,
                                CaptureMode::Region,
                                &foreground,
                                Some(scale),
                                pointer,
                            ),
                            Err(err) => actions::report_failure(app, &err),
                        }
                    });
                    return Ok(());
                }
            }
            let source = Arc::clone(&frame.image);
            let monitor = frame.monitor.clone();
            let foreground = session.foreground.clone();
            let snapshot = session.pointer.clone();
            std::thread::spawn(move || {
                let Some(image) = capture::crop(&source, pixels) else {
                    actions::report_failure(&app, "the selection is empty");
                    return;
                };
                match intent {
                    Intent::Text => actions::finish_text(&app, &image),
                    Intent::Capture | Intent::Colour | Intent::Record | Intent::Scroll => {
                        let pointer = snapshot.as_ref().and_then(|snapshot| {
                            snapshot.place_on_monitor(&monitor, source.dimensions(), Some(pixels))
                        });
                        actions::finish(
                            &app,
                            &image,
                            CaptureMode::Region,
                            &foreground,
                            Some(monitor.scale_factor),
                            pointer,
                        );
                    }
                }
            });
            Ok(())
        }
        Selection::Window { id } => {
            let picked = session
                .windows
                .iter()
                .find(|w| w.id == id)
                .ok_or("the window is no longer there")?
                .clone();
            let foreground = screen::foreground_of(&picked);
            if let Some(delay) = delay {
                let scale = frame.monitor.scale_factor;
                let area = picked.rect;
                crate::timer_bar::after(&app, delay, move |app| {
                    if timed_capture_blocked(app) {
                        return;
                    }
                    let snapshot = crate::pointer::snapshot();
                    match window_now(id, area, scale) {
                        Ok((image, area, scale)) => actions::finish(
                            app,
                            &image,
                            CaptureMode::Window,
                            &foreground,
                            Some(scale),
                            snapshot.and_then(|snapshot| {
                                snapshot.place_in_area(area, image.dimensions())
                            }),
                        ),
                        Err(err) => actions::report_failure(app, &err),
                    }
                });
                return Ok(());
            }
            let monitor = frame.monitor.clone();
            let source = Arc::clone(&frame.image);
            let snapshot = session.pointer.clone();
            std::thread::spawn(move || {
                let image = match window_image_from(&monitor, &source, &picked) {
                    Ok(image) => image,
                    Err(err) => {
                        actions::report_failure(&app, &err);
                        return;
                    }
                };
                match intent {
                    Intent::Text => actions::finish_text(&app, &image),
                    Intent::Capture | Intent::Colour | Intent::Record | Intent::Scroll => {
                        let pointer = snapshot.as_ref().and_then(|snapshot| {
                            snapshot.place_in_area(picked.rect, image.dimensions())
                        });
                        actions::finish(
                            &app,
                            &image,
                            CaptureMode::Window,
                            &foreground,
                            Some(monitor.scale_factor),
                            pointer,
                        );
                    }
                }
            });
            Ok(())
        }
        Selection::Screen => Err("the selection is empty".into()),
    }
}

fn window_now(id: u32, area: Rect, scale: f64) -> Result<(RgbaImage, Rect, f64), String> {
    let windows = screen::desktop().windows;
    let monitors = screen::monitors()?;
    let shown = windows.iter().find(|window| window.id == id);
    let Some((window, monitor)) = shown.and_then(|window| {
        crate::agent::monitor_for(&monitors, window.rect).map(|monitor| (window, monitor))
    }) else {
        return screen::capture_window(id).map(|image| (image, area, scale));
    };
    let source = screen::capture_monitor(monitor.index)?;
    let image = window_image_from(monitor, &source, window)?;
    Ok((image, window.rect, monitor.scale_factor))
}

fn window_image_from(
    monitor: &MonitorInfo,
    source: &RgbaImage,
    window: &WindowInfo,
) -> Result<RgbaImage, String> {
    let relative = Rect {
        x: window.rect.x - monitor.x,
        y: window.rect.y - monitor.y,
        ..window.rect
    };
    let fits = relative.x >= 0
        && relative.y >= 0
        && u64::from(relative.x as u32) + u64::from(relative.width) <= u64::from(monitor.width)
        && u64::from(relative.y as u32) + u64::from(relative.height) <= u64::from(monitor.height);
    if !fits && let Ok(image) = screen::capture_window(window.id) {
        return Ok(image);
    }
    let pixels = monitor_to_image_rect(relative, monitor, source.dimensions());
    capture::crop(source, pixels).ok_or_else(|| "the window is off screen".into())
}

fn bench_config() -> Option<&'static str> {
    static CONFIG: OnceLock<Option<String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| std::env::var("GRAB_IT_OVERLAY_BENCH").ok())
        .as_deref()
}

fn bench_switch(name: &str) -> bool {
    bench_config().is_some_and(|config| has_switch(config, name))
}

fn has_switch(config: &str, name: &str) -> bool {
    config.split(',').any(|switch| switch.trim() == name)
}

fn with_bench_flag(page: &str, on: bool) -> String {
    if !on {
        return page.to_owned();
    }
    let separator = if page.contains('?') { '&' } else { '?' };
    format!("{page}{separator}bench")
}

#[tauri::command]
#[specta::specta]
pub fn overlay_bench_config() -> Option<String> {
    bench_config().map(str::to_owned)
}

#[tauri::command(async)]
#[specta::specta]
pub fn overlay_bench_log(line: String) {
    if bench_config().is_none() {
        return;
    }
    eprintln!("BENCH {}", line.replace(['\r', '\n'], " "));
    #[cfg(target_os = "macos")]
    if let Some(cpu) = bench_cpu() {
        eprintln!("BENCHCPU {cpu}");
    }
}

fn should_make_opaque(is_macos: bool, bench: Option<&str>) -> bool {
    is_macos
        && !bench
            .is_some_and(|config| has_switch(config, "noopaque") || has_switch(config, "noimage"))
}

#[tauri::command]
#[specta::specta]
pub fn overlay_opaque(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, OverlayState>,
) -> Result<(), String> {
    let session_id = {
        let mut guard = state.lock();
        let Phase::Open(session) = &mut *guard else {
            return Err("no capture in progress".into());
        };
        if !session.frames.contains_key(window.label()) {
            return Err("this window is not a capture overlay".into());
        }
        if !should_make_opaque(cfg!(target_os = "macos"), bench_config()) {
            return Ok(());
        }
        if !session.mark_opaque(window.label())? {
            return Ok(());
        }
        trace(format_args!(
            "{} made opaque in {:?}",
            window.label(),
            session.opened.elapsed()
        ));
        session.id
    };
    #[cfg(target_os = "macos")]
    make_opaque_for_session(&app, &window, session_id).map_err(|err| err.to_string())?;
    #[cfg(not(target_os = "macos"))]
    let _ = (app, session_id);
    Ok(())
}

#[cfg(target_os = "macos")]
fn make_opaque_for_session(
    app: &AppHandle,
    window: &WebviewWindow,
    session_id: u64,
) -> tauri::Result<()> {
    let app = app.clone();
    let target = window.clone();
    window.run_on_main_thread(move || {
        let still_open = matches!(
            &*app.state::<OverlayState>().lock(),
            Phase::Open(session)
                if session.id == session_id && session.frames.contains_key(target.label())
        );
        if !still_open {
            return;
        }
        apply_window_opaque(&target, true);
    })
}

#[cfg(target_os = "macos")]
fn set_window_opaque(window: &WebviewWindow, opaque: bool) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        apply_window_opaque(&target, opaque);
    })
}

#[cfg(target_os = "macos")]
fn apply_window_opaque(window: &WebviewWindow, opaque: bool) {
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    let ns_window = ns_window.cast::<AnyObject>();
    if ns_window.is_null() {
        return;
    }
    let Some(colour) = AnyClass::get(c"NSColor") else {
        return;
    };
    unsafe {
        if opaque {
            let visible: Bool = objc2::msg_send![ns_window, isVisible];
            if !visible.as_bool() {
                return;
            }
            let black: *mut AnyObject = objc2::msg_send![colour, blackColor];
            if black.is_null() {
                return;
            }
            let _: () = objc2::msg_send![ns_window, setBackgroundColor: black];
            let _: () = objc2::msg_send![ns_window, setOpaque: Bool::YES];
        } else {
            let clear: *mut AnyObject = objc2::msg_send![colour, clearColor];
            if clear.is_null() {
                return;
            }
            let _: () = objc2::msg_send![ns_window, setOpaque: Bool::NO];
            let _: () = objc2::msg_send![ns_window, setBackgroundColor: clear];
        }
    }
}

#[cfg(target_os = "macos")]
fn bench_cpu() -> Option<String> {
    let out = std::process::Command::new("ps")
        .args(["-axo", "pid=,etime=,time=,comm="])
        .output()
        .ok()?;
    let rows = parse_ps(&String::from_utf8_lossy(&out.stdout));
    Some(cpu_summary(&rows, std::process::id()))
}

#[cfg(any(target_os = "macos", test))]
struct PsRow {
    pid: u32,
    age: f64,
    cpu: f64,
    command: String,
}

#[cfg(any(target_os = "macos", test))]
fn parse_ps(text: &str) -> Vec<PsRow> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let pid = fields.next()?.parse().ok()?;
            let age = ps_seconds(fields.next()?);
            let cpu = ps_seconds(fields.next()?);
            let command = fields.collect::<Vec<_>>().join(" ");
            Some(PsRow {
                pid,
                age,
                cpu,
                command,
            })
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn ps_seconds(text: &str) -> f64 {
    let (days, rest) = text.split_once('-').map_or((0.0, text), |(days, rest)| {
        (days.parse().unwrap_or(0.0), rest)
    });
    let clock = rest.split(':').fold(0.0, |total, part| {
        total * 60.0 + part.parse::<f64>().unwrap_or(0.0)
    });
    days * 86_400.0 + clock
}

#[cfg(any(target_os = "macos", test))]
fn cpu_summary(rows: &[PsRow], me: u32) -> String {
    let age = rows
        .iter()
        .find(|row| row.pid == me)
        .map_or(f64::MAX, |row| row.age);
    let ws: f64 = rows
        .iter()
        .filter(|row| row.command.ends_with("WindowServer"))
        .map(|row| row.cpu)
        .sum();
    let gpu: f64 = rows
        .iter()
        .filter(|row| row.command.contains("WebKit.GPU") && row.age <= age + 1.0)
        .map(|row| row.cpu)
        .sum();
    let app: f64 = rows
        .iter()
        .filter(|row| row.pid == me)
        .map(|row| row.cpu)
        .sum();
    format!("ws={ws:.2} gpu={gpu:.2} app={app:.2}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, y: i32, width: u32, height: u32) -> MonitorInfo {
        MonitorInfo {
            index: 0,
            name: "test".into(),
            x,
            y,
            width,
            height,
            scale_factor: 1.0,
            is_primary: true,
        }
    }

    fn window(id: u32, x: i32, y: i32, width: u32, height: u32) -> WindowInfo {
        WindowInfo {
            id,
            app_name: "app".into(),
            title: "title".into(),
            rect: Rect {
                x,
                y,
                width,
                height,
            },
        }
    }

    #[test]
    fn each_of_three_displays_in_a_row_gets_its_own_overlay() {
        let spot = |x, scale| (PhysicalPosition::new(x, 0), scale);
        let on_a_mac = [spot(0, 1.0), spot(3840, 2.0), spot(3840, 1.0)];
        for (display, x) in [0, 1920, 3840].into_iter().enumerate() {
            assert_eq!(spot_at((x, 0), &on_a_mac, true), Some(display));
        }
        let on_windows = [spot(0, 1.0), spot(3840, 2.0), spot(1920, 1.0)];
        for (display, x) in [0, 3840, 1920].into_iter().enumerate() {
            assert_eq!(spot_at((x, 0), &on_windows, false), Some(display));
        }
        assert_eq!(spot_at((500, 0), &on_a_mac, true), None);
    }

    #[test]
    fn a_cancelled_opening_cannot_replace_the_reopened_chooser() {
        let mut phase = Phase::Idle;
        assert!(phase.take_chooser().is_none());
        let first = phase.begin(true).unwrap();
        assert!(phase.take_chooser().is_some());
        let reopened = phase.begin(true).unwrap();
        assert!(!phase.opening(first));
        assert!(phase.opening(reopened));
    }

    #[test]
    fn the_area_held_last_decides_where_the_guide_shows() {
        let mut session = Session {
            id: 1,
            mode: CaptureMode::Region,
            intent: Intent::Scroll,
            all_in_one: true,
            restore_region: true,
            opened: Instant::now(),
            holders: Vec::new(),
            choice: None,
            foreground: Foreground::default(),
            previous_app: None,
            frames: HashMap::new(),
            windows: Vec::new(),
            pointer: None,
            #[cfg(target_os = "windows")]
            freeze: None,
        };
        assert!(!session.held_elsewhere("a"));
        session.hold("a", true);
        assert!(!session.held_elsewhere("a"));
        assert!(session.held_elsewhere("b"));
        session.hold("b", true);
        assert!(session.held_elsewhere("a"));
        assert!(!session.held_elsewhere("b"));
        session.hold("b", false);
        assert!(!session.held_elsewhere("a"));
        assert!(session.held_elsewhere("b"));
        session.hold("a", false);
        assert!(!session.held_elsewhere("b"));
    }

    #[test]
    fn a_claim_whose_screens_never_froze_goes_stale() {
        let mut phase = Phase::Idle;
        assert!(!phase.stale_opening(Instant::now()));
        phase.begin(false).unwrap();
        let now = Instant::now();
        assert!(!phase.stale_opening(now));
        assert!(!phase.stale_opening(now + STALE_OPENING / 2));
        assert!(phase.stale_opening(now + STALE_OPENING + Duration::from_secs(1)));
    }

    #[test]
    fn only_a_session_with_no_overlay_on_screen_is_abandoned() {
        let late = READY_TIMEOUT + Duration::from_secs(2);
        assert!(!abandoned(Duration::from_millis(200), &[false, false]));
        assert!(!abandoned(late, &[true, false]));
        assert!(abandoned(late, &[false, false]));
        assert!(abandoned(late, &[]));
    }

    #[test]
    fn a_new_start_releases_the_tick_hold_and_the_late_dismiss_does_nothing() {
        let mut hold = TickHold::new();
        let (first, before) = hold.hold("first");
        assert_eq!(before, None);
        assert_eq!(hold.release(), Some("first"));
        assert_eq!(hold.release(), None);
        let (second, _) = hold.hold("second");
        assert_eq!(hold.release_if(first), None);
        assert_eq!(hold.release_if(second), Some("second"));
        assert_eq!(hold.release_if(second), None);
        hold.hold("third");
        assert_eq!(hold.hold("fourth").1, Some("third"));
    }

    #[test]
    fn the_tick_holds_only_a_toolbar_capture_done_at_once() {
        let at_once = None;
        for intent in [Intent::Capture, Intent::Text, Intent::Colour] {
            assert!(holds_for_tick(true, true, intent, at_once, false));
        }
        assert!(!holds_for_tick(
            false,
            true,
            Intent::Capture,
            at_once,
            false
        ));
        assert!(!holds_for_tick(
            true,
            false,
            Intent::Capture,
            at_once,
            false
        ));
        assert!(!holds_for_tick(
            true,
            true,
            Intent::Capture,
            Some(Duration::from_secs(3)),
            false
        ));
        assert!(!holds_for_tick(true, true, Intent::Capture, at_once, true));
        assert!(!holds_for_tick(true, true, Intent::Record, at_once, false));
        assert!(!holds_for_tick(true, true, Intent::Scroll, at_once, false));
    }

    #[test]
    fn only_the_chooser_can_be_dismissed_by_its_shortcut() {
        let mut phase = Phase::Idle;
        let direct = phase.begin(false).unwrap();
        assert!(phase.take_chooser().is_none());
        assert!(phase.opening(direct));

        for chooser in [false, true] {
            let mut phase = Phase::Open(Session {
                id: 1,
                mode: CaptureMode::Region,
                intent: Intent::Record,
                all_in_one: chooser,
                restore_region: chooser,
                opened: Instant::now(),
                holders: Vec::new(),
                choice: None,
                foreground: Foreground::default(),
                previous_app: None,
                frames: HashMap::new(),
                windows: Vec::new(),
                pointer: None,
                #[cfg(target_os = "windows")]
                freeze: None,
            });
            assert_eq!(phase.take_chooser().is_some(), chooser);
            assert_eq!(matches!(phase, Phase::Idle), chooser);
        }
    }

    #[test]
    fn windows_are_moved_to_the_monitor_origin_and_offscreen_ones_dropped() {
        let right = monitor(1920, 0, 1280, 1024);
        let windows = [
            window(1, 2000, 100, 300, 200),
            window(2, 10, 10, 300, 200),
            window(3, 1800, 0, 300, 200),
        ];
        let shown = windows_on_monitor(&right, &windows);
        let ids: Vec<u32> = shown.iter().map(|w| w.id).collect();
        assert_eq!(ids, vec![1, 3]);
        assert_eq!((shown[0].x, shown[0].y), (80, 100));
        assert_eq!(shown[1].x, -120);
    }

    #[test]
    fn windows_with_only_a_sliver_on_screen_are_not_offered() {
        let whole = Rect {
            x: 1900,
            y: 1060,
            width: 800,
            height: 600,
        };
        let corner = Rect {
            width: 20,
            height: 4,
            ..whole
        };
        assert!(!shows_enough(corner, whole, 16));
        assert!(shows_enough(
            Rect {
                width: 120,
                height: 600,
                ..whole
            },
            whole,
            16
        ));
        let tiny = Rect {
            width: 10,
            height: 10,
            ..whole
        };
        assert!(shows_enough(tiny, tiny, 16));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_window_parked_in_the_corner_is_left_out_of_the_picker() {
        let screen = monitor(0, 0, 1920, 1080);
        let windows = [
            window(1, 1919, 1079, 1200, 800),
            window(2, 100, 100, 1200, 800),
            window(3, -1199, 1079, 1200, 800),
        ];
        let ids: Vec<u32> = windows_on_monitor(&screen, &windows)
            .iter()
            .map(|w| w.id)
            .collect();
        assert_eq!(ids, vec![2]);
    }

    #[test]
    fn only_an_editor_opened_now_keeps_grab_it_in_front() {
        let region = Selection::Region {
            rect: CssRect {
                x: 0.0,
                y: 0.0,
                width: 10.0,
                height: 10.0,
            },
            viewport_width: 100.0,
            window_id: None,
        };
        let point = Selection::Point {
            x: 1.0,
            y: 1.0,
            viewport_width: 100.0,
        };
        let editor = AfterCapture::Editor;
        assert!(opens_editor(Intent::Capture, None, &region, editor));
        assert!(opens_editor(
            Intent::Capture,
            None,
            &Selection::Screen,
            editor
        ));
        assert!(opens_editor(
            Intent::Capture,
            None,
            &Selection::Window { id: 1 },
            editor
        ));
        assert!(!opens_editor(
            Intent::Capture,
            None,
            &region,
            AfterCapture::QuickAccess
        ));
        assert!(!opens_editor(
            Intent::Capture,
            None,
            &region,
            AfterCapture::Nothing
        ));
        let timer = Some(Duration::from_secs(3));
        assert!(!opens_editor(Intent::Capture, timer, &region, editor));
        assert!(!opens_editor(Intent::Text, None, &region, editor));
        assert!(!opens_editor(Intent::Colour, None, &point, editor));
        assert!(!opens_editor(Intent::Record, None, &region, editor));
    }

    #[test]
    fn monitor_units_scale_to_image_pixels() {
        let retina = monitor(0, 0, 1440, 900);
        let rect = Rect {
            x: 10,
            y: 20,
            width: 100,
            height: 50,
        };
        assert_eq!(
            monitor_to_image_rect(rect, &retina, (2880, 1800)),
            Rect {
                x: 20,
                y: 40,
                width: 200,
                height: 100
            }
        );
        assert_eq!(monitor_to_image_rect(rect, &retina, (1440, 900)), rect);
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn frozen_frames_are_sent_as_top_down_bgra_bitmaps() {
        let image = RgbaImage::from_fn(3, 2, |x, y| {
            image::Rgba([x as u8 + 10, y as u8 + 20, 7, 200])
        });
        let bmp = encode_bmp(&image).unwrap();

        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(u32_at(&bmp, 2) as usize, bmp.len());
        let offset = u32_at(&bmp, 10) as usize;
        assert_eq!(offset, 14 + 40);
        assert_eq!(u32_at(&bmp, 14), 40);
        assert_eq!(u32_at(&bmp, 18), 3);
        assert_eq!(u32_at(&bmp, 22) as i32, -2);
        assert_eq!(u16::from_le_bytes([bmp[28], bmp[29]]), 32);
        assert_eq!(u32_at(&bmp, 30), 0, "BI_RGB");
        assert_eq!(u32_at(&bmp, 34) as usize, 3 * 2 * 4);
        let first = &bmp[offset..offset + 4];
        assert_eq!(first, [7, 20, 10, 200]);
        let decoded = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp)
            .unwrap()
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (3, 2));
        for (got, want) in decoded.pixels().zip(image.pixels()) {
            assert_eq!(&got.0[..3], &want.0[..3]);
        }
    }

    #[test]
    fn picked_windows_are_cropped_from_the_frozen_frame() {
        let mon = monitor(100, 0, 4, 4);
        let source = RgbaImage::from_fn(4, 4, |x, y| image::Rgba([x as u8, y as u8, 0, 255]));
        let image = window_image_from(&mon, &source, &window(1, 101, 2, 2, 2)).unwrap();
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.get_pixel(0, 0), &image::Rgba([1, 2, 0, 255]));
    }

    #[test]
    fn selections_deserialize_from_the_frontend() {
        let region: Selection = serde_json::from_str(
            r#"{"kind":"region","rect":{"x":1,"y":2,"width":3,"height":4},"viewportWidth":800}"#,
        )
        .unwrap();
        assert_eq!(
            region,
            Selection::Region {
                rect: CssRect {
                    x: 1.0,
                    y: 2.0,
                    width: 3.0,
                    height: 4.0
                },
                viewport_width: 800.0,
                window_id: None,
            }
        );
        let window: Selection = serde_json::from_str(r#"{"kind":"window","id":7}"#).unwrap();
        assert_eq!(window, Selection::Window { id: 7 });
    }

    #[test]
    fn clicked_points_map_to_image_pixels() {
        assert_eq!(
            css_to_image_point(10.0, 20.0, 1.0, (100, 100)),
            Some((10, 20))
        );
        assert_eq!(
            css_to_image_point(10.5, 20.0, 2.0, (400, 400)),
            Some((21, 40))
        );
        assert_eq!(
            css_to_image_point(100.0, 100.0, 1.0, (100, 100)),
            Some((99, 99))
        );
        assert_eq!(css_to_image_point(-3.0, 5.0, 1.0, (100, 100)), Some((0, 5)));
        assert_eq!(css_to_image_point(1.0, 1.0, 0.0, (100, 100)), None);
        assert_eq!(css_to_image_point(f64::NAN, 1.0, 1.0, (100, 100)), None);
        assert_eq!(css_to_image_point(1.0, 1.0, 1.0, (0, 0)), None);
    }

    #[test]
    fn point_selections_and_intents_use_the_frontend_spelling() {
        let point: Selection =
            serde_json::from_str(r#"{"kind":"point","x":3.5,"y":4,"viewportWidth":1280}"#).unwrap();
        assert_eq!(
            point,
            Selection::Point {
                x: 3.5,
                y: 4.0,
                viewport_width: 1280.0
            }
        );
        assert_eq!(serde_json::to_value(Intent::Colour).unwrap(), "color");
        assert_eq!(serde_json::to_value(Intent::Text).unwrap(), "text");
        assert_eq!(serde_json::to_value(Intent::Capture).unwrap(), "capture");
        assert_eq!(serde_json::to_value(Intent::Record).unwrap(), "record");
        assert_eq!(serde_json::to_value(Intent::Scroll).unwrap(), "scroll");
    }

    #[test]
    fn all_in_one_finishes_with_what_its_toolbar_chose() {
        let choice = Choice {
            intent: Some(Intent::Text),
            mode: Some(CaptureMode::Region),
            delay_seconds: None,
            scroll_by_hand: None,
        };
        assert_eq!(
            resolve(true, Intent::Capture, CaptureMode::Region, Some(choice)),
            Resolved {
                intent: Intent::Text,
                mode: CaptureMode::Region,
                delay: None,
            }
        );
        assert_eq!(
            resolve(false, Intent::Colour, CaptureMode::Region, Some(choice)),
            Resolved {
                intent: Intent::Colour,
                mode: CaptureMode::Region,
                delay: None,
            }
        );
        assert_eq!(
            resolve(true, Intent::Capture, CaptureMode::Region, None),
            Resolved {
                intent: Intent::Capture,
                mode: CaptureMode::Region,
                delay: None,
            }
        );
    }

    #[test]
    fn the_timer_only_delays_screenshots() {
        let timed = |intent, seconds| Choice {
            intent: Some(intent),
            mode: Some(CaptureMode::Screen),
            delay_seconds: Some(seconds),
            scroll_by_hand: None,
        };
        let delay =
            |choice| resolve(true, Intent::Capture, CaptureMode::Region, Some(choice)).delay;
        assert_eq!(
            delay(timed(Intent::Capture, 5)),
            Some(Duration::from_secs(5))
        );
        assert_eq!(delay(timed(Intent::Capture, 0)), None);
        assert_eq!(
            delay(timed(Intent::Capture, 600)),
            Some(Duration::from_secs(10))
        );
        assert_eq!(delay(timed(Intent::Text, 5)), None);
        assert_eq!(delay(timed(Intent::Colour, 5)), None);
        assert_eq!(delay(timed(Intent::Record, 5)), None);
        assert_eq!(
            resolve(
                false,
                Intent::Capture,
                CaptureMode::Region,
                Some(timed(Intent::Capture, 5))
            )
            .delay,
            None
        );
    }

    #[test]
    fn choices_reach_the_other_overlays_in_the_frontend_spelling() {
        let choice = Choice {
            intent: Some(Intent::Text),
            mode: Some(CaptureMode::Region),
            delay_seconds: Some(5),
            scroll_by_hand: None,
        };
        assert_eq!(
            serde_json::to_value(choice).unwrap(),
            serde_json::json!({"intent": "text", "mode": "region", "delaySeconds": 5})
        );
        let shared = Some(choice);
        assert_eq!(
            resolve(true, Intent::Capture, CaptureMode::Region, None.or(shared)),
            Resolved {
                intent: Intent::Text,
                mode: CaptureMode::Region,
                delay: None,
            }
        );
    }

    #[test]
    fn a_late_page_is_told_the_choice_made_so_far() {
        let info = OverlayInfo {
            mode: CaptureMode::Region,
            intent: Intent::Capture,
            all_in_one: true,
            region_shortcut: false,
            choice: Some(Choice {
                intent: Some(Intent::Text),
                mode: Some(CaptureMode::Region),
                delay_seconds: Some(3),
                scroll_by_hand: None,
            }),
            monitor_width: 100,
            monitor_height: 100,
            image_width: 100,
            windows: Vec::new(),
            lists_windows: true,
            top_inset: 0.0,
            last_region: None,
            pointer_here: true,
            bar_centre: None,
            monitor_name: "eDP-1".into(),
            scroll_by_hand: false,
            held_elsewhere: false,
            toolbar_tick: false,
            copy_to_clipboard: true,
        };
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(value["allInOne"], true);
        assert_eq!(
            value["choice"],
            serde_json::json!({"intent": "text", "mode": "region", "delaySeconds": 3})
        );
        let none = OverlayInfo {
            choice: None,
            ..info
        };
        assert!(serde_json::to_value(&none).unwrap()["choice"].is_null());
    }

    #[test]
    fn choices_and_screen_selections_deserialize_from_the_frontend() {
        let choice: Choice =
            serde_json::from_str(r#"{"intent":"color","mode":"window","delaySeconds":3}"#).unwrap();
        assert_eq!(
            choice,
            Choice {
                intent: Some(Intent::Colour),
                mode: Some(CaptureMode::Window),
                delay_seconds: Some(3),
                scroll_by_hand: None,
            }
        );
        assert_eq!(
            serde_json::from_str::<Choice>("{}").unwrap(),
            Choice::default()
        );
        let screen: Selection = serde_json::from_str(r#"{"kind":"screen"}"#).unwrap();
        assert_eq!(screen, Selection::Screen);
    }

    #[test]
    fn screen_stitches_every_frozen_monitor() {
        let part = |x: i32, value: u8| {
            (
                MonitorInfo {
                    scale_factor: f64::from(value),
                    ..monitor(x, 0, 2, 2)
                },
                Arc::new(RgbaImage::from_pixel(2, 2, image::Rgba([value, 0, 0, 255]))),
            )
        };
        let parts = vec![part(2, 2), part(0, 1)];
        let (image, scale) = stitch_parts(&parts).unwrap();
        assert_eq!(image.dimensions(), (4, 2));
        assert_eq!(image.get_pixel(0, 0).0[0], 1);
        assert_eq!(image.get_pixel(3, 1).0[0], 2);
        let expected_scale = if cfg!(target_os = "macos") { 2.0 } else { 1.0 };
        assert_eq!(scale, Some(expected_scale));
        assert!(stitch_parts(&[]).is_err());
    }

    #[test]
    fn the_toolbar_can_open_without_preselecting_the_last_region() {
        let monitor = monitor(0, 0, 100, 100);
        let rect = Rect {
            x: 10,
            y: 10,
            width: 40,
            height: 40,
        };
        let mut session = Session {
            id: 1,
            mode: CaptureMode::Region,
            intent: Intent::Capture,
            all_in_one: true,
            restore_region: false,
            choice: None,
            foreground: Foreground::default(),
            previous_app: None,
            opened: Instant::now(),
            holders: Vec::new(),
            frames: HashMap::from([(
                "overlay-test".into(),
                Frame {
                    monitor: monitor.clone(),
                    image: Arc::new(RgbaImage::new(100, 100)),
                    encoded: Encoded::default(),
                    responded: false,
                    opaque: false,
                },
            )]),
            windows: Vec::new(),
            pointer: None,
            #[cfg(target_os = "windows")]
            freeze: None,
        };
        let last = LastRegionState(Mutex::new(Some(LastRegion { monitor, rect })));
        assert_eq!(session.initial_region("overlay-test", &last), None);
        assert!(session.region_shortcut());

        session.restore_region = true;
        assert_eq!(session.initial_region("overlay-test", &last), Some(rect));
        assert!(!session.region_shortcut());
    }

    #[test]
    fn the_last_region_is_offered_only_on_its_own_monitor() {
        let left = MonitorInfo {
            name: "DP-1".into(),
            ..monitor(0, 0, 1920, 1080)
        };
        let right = MonitorInfo {
            index: 1,
            name: "DP-2".into(),
            ..monitor(1920, 0, 1280, 1024)
        };
        let rect = Rect {
            x: 100,
            y: 50,
            width: 1280,
            height: 720,
        };
        let last = LastRegion {
            monitor: left.clone(),
            rect,
        };
        let both = [left.clone(), right.clone()];
        assert_eq!(
            last_region_on(Some(&last), &left, &both, (1920, 1080)),
            Some(rect)
        );
        assert_eq!(
            last_region_on(Some(&last), &right, &both, (1280, 1024)),
            None
        );
        assert_eq!(last_region_on(None, &left, &both, (1920, 1080)), None);
        assert_eq!(
            last_region_on(Some(&last), &left, &both, (1000, 1080)),
            None
        );
    }

    #[test]
    fn the_last_region_stays_on_its_monitor_after_the_indices_swap() {
        let screen = |index: usize, name: &str, x: i32| MonitorInfo {
            index,
            name: name.into(),
            ..monitor(x, 0, 1920, 1080)
        };
        let rect = Rect {
            x: 10,
            y: 10,
            width: 100,
            height: 100,
        };
        let last = LastRegion {
            monitor: screen(0, "DP-1", 0),
            rect,
        };
        let dp2 = screen(0, "DP-2", 0);
        let dp1 = screen(1, "DP-1", 1920);
        let monitors = [dp2.clone(), dp1.clone()];
        assert_eq!(
            last_region_on(Some(&last), &dp1, &monitors, (1920, 1080)),
            Some(rect)
        );
        assert_eq!(
            last_region_on(Some(&last), &dp2, &monitors, (1920, 1080)),
            None
        );
    }

    #[test]
    fn overlay_info_sends_the_last_region_in_the_frontend_spelling() {
        let info = OverlayInfo {
            mode: CaptureMode::Region,
            intent: Intent::Capture,
            all_in_one: true,
            region_shortcut: false,
            choice: None,
            monitor_width: 1920,
            monitor_height: 1080,
            image_width: 1920,
            windows: vec![],
            lists_windows: true,
            top_inset: 0.0,
            last_region: Some(Rect {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            }),
            pointer_here: false,
            bar_centre: Some(crate::record_bar::CssPoint { x: 960.0, y: 42.0 }),
            monitor_name: "DELL U2720Q".into(),
            scroll_by_hand: true,
            held_elsewhere: true,
            toolbar_tick: false,
            copy_to_clipboard: true,
        };
        let value = serde_json::to_value(&info).unwrap();
        assert_eq!(
            value["lastRegion"],
            serde_json::json!({ "x": 1, "y": 2, "width": 3, "height": 4 })
        );
        assert_eq!(value["allInOne"], true);
        let none = OverlayInfo {
            last_region: None,
            ..info
        };
        assert!(serde_json::to_value(&none).unwrap()["lastRegion"].is_null());
        assert_eq!(value["pointerHere"], false);
        assert_eq!(
            value["barCentre"],
            serde_json::json!({ "x": 960.0, "y": 42.0 })
        );
        assert_eq!(value["monitorName"], "DELL U2720Q");
        assert_eq!(value["scrollByHand"], true);
        assert_eq!(value["heldElsewhere"], true);
        let unknown = OverlayInfo {
            bar_centre: None,
            ..none
        };
        assert!(serde_json::to_value(&unknown).unwrap()["barCentre"].is_null());
    }

    #[test]
    fn a_remembered_region_finds_its_monitor_again() {
        let monitor = |index: usize, name: &str, width: u32| MonitorInfo {
            index,
            name: name.into(),
            x: 0,
            y: 0,
            width,
            height: 1080,
            scale_factor: 1.0,
            is_primary: index == 0,
        };
        let wanted = monitor(1, "DP-2", 1920);
        let reordered = [monitor(0, "DP-2", 1920), monitor(1, "HDMI-1", 1920)];
        assert_eq!(find_monitor(&wanted, &reordered).map(|m| m.index), Some(0));
        let renamed = [monitor(0, "eDP-1", 2560), monitor(1, "DP-3", 1920)];
        assert_eq!(find_monitor(&wanted, &renamed).map(|m| m.index), Some(1));
        let resized = [monitor(0, "eDP-1", 2560), monitor(1, "DP-2", 2560)];
        assert_eq!(find_monitor(&wanted, &resized), None);
        assert_eq!(find_monitor(&wanted, &[]), None);
    }

    #[test]
    fn a_remembered_region_tells_two_identical_monitors_apart() {
        let monitor = |index: usize, x: i32| MonitorInfo {
            index,
            name: "DELL U2720Q".into(),
            x,
            y: 0,
            width: 3840,
            height: 2160,
            scale_factor: 1.5,
            is_primary: index == 0,
        };
        let (left, right) = (monitor(0, 0), monitor(1, 3840));
        let both = [left.clone(), right.clone()];
        assert_eq!(find_monitor(&left, &both), Some(&left));
        assert_eq!(find_monitor(&right, &both), Some(&right));
        let listed_the_other_way = [monitor(0, 3840), monitor(1, 0)];
        assert_eq!(
            find_monitor(&right, &listed_the_other_way).map(|m| m.index),
            Some(0)
        );
        let moved = [monitor(0, 0), monitor(1, -3840)];
        assert_eq!(find_monitor(&right, &moved).map(|m| m.index), Some(1));

        let last = LastRegion {
            monitor: right.clone(),
            rect: Rect {
                x: 10,
                y: 10,
                width: 50,
                height: 50,
            },
        };
        assert_eq!(
            last_region_on(Some(&last), &left, &both, (3840, 2160)),
            None
        );
        assert_eq!(
            last_region_on(Some(&last), &right, &both, (3840, 2160)),
            Some(last.rect)
        );
    }

    #[test]
    fn overlays_are_placed_in_each_display_s_own_points() {
        let one_x = logical_frame(
            PhysicalPosition::new(640, -1080),
            PhysicalSize::new(2560, 1080),
            1.0,
        );
        assert_eq!(
            one_x,
            (
                LogicalPosition::new(640.0, -1080.0),
                LogicalSize::new(2560.0, 1080.0)
            )
        );
        let two_x = logical_frame(
            PhysicalPosition::new(6400, 0),
            PhysicalSize::new(3840, 2160),
            2.0,
        );
        assert_eq!(
            two_x,
            (
                LogicalPosition::new(3200.0, 0.0),
                LogicalSize::new(1920.0, 1080.0)
            )
        );
    }

    #[test]
    fn a_scale_that_is_not_a_positive_number_counts_as_one() {
        let frame = (
            PhysicalPosition::new(-1920, 0),
            PhysicalSize::new(1920, 1080),
        );
        let expected = (
            LogicalPosition::new(-1920.0, 0.0),
            LogicalSize::new(1920.0, 1080.0),
        );
        for scale in [0.0, -2.0, f64::NAN] {
            assert_eq!(logical_frame(frame.0, frame.1, scale), expected);
        }
    }

    #[test]
    fn bench_switches_are_whole_names() {
        assert!(has_switch("cap60,png", "png"));
        assert!(has_switch(" probe , raw", "raw"));
        assert!(!has_switch("", "png"));
        assert!(!has_switch("nopng", "png"));
    }

    #[test]
    fn bench_flag_joins_the_route_query() {
        assert_eq!(
            with_bench_flag("index.html#/overlay", false),
            "index.html#/overlay"
        );
        assert_eq!(
            with_bench_flag("index.html#/overlay", true),
            "index.html#/overlay?bench"
        );
        assert_eq!(
            with_bench_flag("index.html#/overlay?instant", true),
            "index.html#/overlay?instant&bench"
        );
    }

    #[test]
    fn ps_times_are_seconds() {
        assert_eq!(ps_seconds("0:01.50"), 1.5);
        assert_eq!(ps_seconds("02:03"), 123.0);
        assert_eq!(ps_seconds("1:00:00"), 3600.0);
        assert_eq!(ps_seconds("2-00:00:01"), 172_801.0);
    }

    #[test]
    fn only_macos_without_opacity_disabled_switches_to_opaque() {
        assert!(should_make_opaque(true, None));
        assert!(should_make_opaque(true, Some("")));
        assert!(should_make_opaque(true, Some("noloupe,probe")));
        assert!(!should_make_opaque(true, Some("noopaque")));
        assert!(!should_make_opaque(true, Some("noloupe, noopaque")));
        assert!(!should_make_opaque(true, Some("noimage")));
        assert!(!should_make_opaque(false, None));
        assert!(!should_make_opaque(false, Some("")));
    }

    #[test]
    fn sessions_track_each_overlays_opacity_independently_and_reject_spares() {
        let state = OverlayState::default();
        state.seed_open_session(&["overlay-1", "overlay-2"]);
        let mut guard = state.lock();
        let Phase::Open(session) = &mut *guard else {
            panic!("expected an open session");
        };

        assert!(!session.frames["overlay-1"].opaque);
        assert!(!session.frames["overlay-2"].opaque);
        assert_eq!(session.mark_opaque("overlay-1"), Ok(true));
        assert!(session.frames["overlay-1"].opaque);
        assert!(!session.frames["overlay-2"].opaque);
        assert_eq!(session.mark_opaque("overlay-1"), Ok(false));
        assert_eq!(session.mark_opaque("overlay-2"), Ok(true));
        assert!(session.frames["overlay-2"].opaque);
        assert_eq!(
            session.mark_opaque("overlay-spare"),
            Err("this window is not a capture overlay")
        );
        drop(guard);

        state.seed_open_session(&["overlay-1"]);
        let guard = state.lock();
        let Phase::Open(next) = &*guard else {
            panic!("expected a fresh open session");
        };
        assert!(!next.frames["overlay-1"].opaque);
    }

    #[test]
    fn cpu_counts_only_this_apps_gpu_process() {
        let text = "\
  100 10-00:00:00 5:00.00 /System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer
  200      01:00 0:02.00 /Applications/grab-it
  300      00:59 0:01.25 /System/Library/Frameworks/WebKit.framework/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU
  400   01:00:00 0:09.00 /System/Library/Frameworks/WebKit.framework/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU
  not a row
";
        let rows = parse_ps(text);
        assert_eq!(rows.len(), 4);
        assert_eq!(cpu_summary(&rows, 200), "ws=300.00 gpu=1.25 app=2.00");
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires a live X11 display (run under Xvfb)"]
    fn live_x11_windows_are_read_from_a_scaled_screen_with_their_menus() {
        use x11rb::{
            COPY_DEPTH_FROM_PARENT,
            connection::Connection as _,
            protocol::xproto::{
                AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, WindowClass,
            },
            wrapper::ConnectionExt as _,
        };

        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        conn.change_property8(
            PropMode::REPLACE,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            b"Xft.dpi:\t192\n",
        )
        .unwrap();
        let painted = |x: i16, y: i16, width: u16, height: u16, colour: u32| {
            let id = conn.generate_id().unwrap();
            let look = CreateWindowAux::new()
                .background_pixel(colour)
                .override_redirect(1);
            conn.create_window(
                COPY_DEPTH_FROM_PARENT,
                id,
                root,
                x,
                y,
                width,
                height,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &look,
            )
            .unwrap();
            conn.map_window(id).unwrap();
            id
        };
        let app = painted(700, 420, 300, 200, 0x0000_00ff);
        let _menu = painted(720, 440, 60, 50, 0x0000_ff00);
        let list = conn
            .intern_atom(false, b"_NET_CLIENT_LIST_STACKING")
            .unwrap()
            .reply()
            .unwrap()
            .atom;
        conn.change_property32(PropMode::REPLACE, root, list, AtomEnum::WINDOW, &[app])
            .unwrap();
        conn.sync().unwrap();

        let monitors = screen::monitors().unwrap();
        assert_eq!(monitors[0].scale_factor, 2.0);
        assert_eq!((monitors[0].width, monitors[0].height), (1280, 800));
        let listed = windows_on_monitor(&monitors[0], &screen::desktop().windows);
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].x, listed[0].y), (700, 420));

        let area = screen::desktop().windows[0].rect;
        let (image, area, _) = window_now(app, area, 1.0).unwrap();
        assert_eq!((area.width, area.height), (300, 200));
        assert_eq!(image.dimensions(), (300, 200));
        assert_eq!(image.get_pixel(5, 5).0, [0, 0, 255, 255]);
        assert_eq!(image.get_pixel(30, 30).0, [0, 255, 0, 255], "the menu");
    }
}
