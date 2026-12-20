//! The region and window overlay.
//!
//! Every monitor is frozen first, then shown fullscreen in a borderless
//! window per monitor. The user drags a region, or hovers and clicks a
//! window, on the frozen image; Esc cancels. Selections arrive in the
//! overlay's CSS pixels and are converted with the frozen image's own
//! pixels-per-CSS-pixel, so monitors with different scale factors each crop
//! correctly.
//!
//! A selection has to appear the moment it is asked for, so nothing the
//! user waits on is left to do then:
//!
//! - A spare overlay per monitor is kept hidden with its page loaded
//!   ([`prewarm_later`]), so starting a selection creates no window and
//!   loads no page. Monitors without a spare get a window made on the spot.
//! - On macOS the overlay is see-through and is shown as soon as the
//!   monitors are frozen. The frozen image is still being sent to the page
//!   then, and slides in under the dim unnoticed, being the same picture as
//!   the desktop behind it.
//! - On Windows each monitor is put on screen the moment it is captured,
//!   in a bare window of its own ([`crate::freeze`]), so the desktop stops
//!   where it was captured. The see-through overlays are shown over those
//!   together, once every page is up, and their images follow as on macOS.
//! - On X11 each overlay waits for its own frozen image ([`overlay_ready`]).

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

/// Overlay windows are labelled `overlay-<n>`.
pub const LABEL_PREFIX: &str = "overlay-";

/// Emitted to a spare overlay when a selection starts on it. Mirrors
/// `START_EVENT` in src/overlay/api.ts.
const START_EVENT: &str = "overlay-start";

/// Emitted to every overlay of an All-in-one selection when one of them
/// changes the toolbar's mode or Timer, with the [`Choice`]. Mirrors
/// `CHOICE_EVENT` in src/overlay/api.ts.
const CHOICE_EVENT: &str = "overlay-choice";

/// Sent when an area is held or let go on any display; each overlay then
/// asks [`overlay_held_elsewhere`]. Mirrors `HOLD_EVENT` in src/overlay/api.ts.
const HOLD_EVENT: &str = "overlay-hold";

/// Sent when the Windows overlays have been shown together.
#[cfg(target_os = "windows")]
const REVEALED_EVENT: &str = "overlay-revealed";

/// Whether overlays are see-through and shown the moment the monitors are
/// frozen, ahead of their frozen image.
const INSTANT: bool = cfg!(target_os = "macos");

/// The overlay's page. It learns how its window is shown before first paint.
const PAGE: &str = if INSTANT {
    "index.html#/overlay?instant"
} else if cfg!(target_os = "windows") {
    "index.html#/overlay?windows"
} else {
    "index.html#/overlay"
};

/// A frozen monitor as an image file for its overlay's page, or why it
/// could not be encoded. Filled in once, off the main thread.
type Encoded = Arc<OnceLock<Result<Vec<u8>, String>>>;

struct Frame {
    monitor: MonitorInfo,
    image: Arc<RgbaImage>,
    /// `image` for the page ([`encode_for_page`]), being written from the
    /// moment the monitor froze.
    encoded: Encoded,
    /// On Windows the page is ready to be shown. On macOS it has asked what
    /// to show.
    responded: bool,
    /// macOS: the window has been switched to opaque once its frozen image
    /// was painted.
    opaque: bool,
}

/// What the overlay's selection is for. Mirrors `Intent` in
/// src/overlay/api.ts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Intent {
    /// Save the selection as a capture.
    #[default]
    Capture,
    /// Read the text in the selection and copy it.
    Text,
    /// Copy the colour of the clicked pixel.
    #[serde(rename = "color")]
    Colour,
    /// Record the selection as an MP4 or an animated GIF.
    Record,
    /// Stitch manually scrolled frames of the selected area.
    Scroll,
}

struct Session {
    /// Tells this session apart from a later one.
    id: u64,
    mode: CaptureMode,
    intent: Intent,
    /// Opened by All-in-one: the page shows its mode toolbar, and
    /// [`overlay_finish`] takes the mode and intent chosen there.
    all_in_one: bool,
    /// Whether the action that opened this session starts with the last region.
    restore_region: bool,
    /// What the toolbar last chose on any monitor, so every overlay
    /// finishes the same way whichever one the selection is made on.
    choice: Option<Choice>,
    foreground: Foreground,
    /// macOS: the app that was active when the overlay opened, given the
    /// focus back when it closes ([`give_back_focus`]).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    previous_app: Option<u32>,
    /// When the overlays were put on screen, so one that can no longer be
    /// seen is told apart from one still being shown ([`clear_stale`]).
    opened: Instant,
    /// The overlays holding an area, oldest first: Scroll's guide shows
    /// only on the last one ([`overlay_hold`]).
    holders: Vec<String>,
    /// Frozen monitors, by overlay window label.
    frames: HashMap<String, Frame>,
    /// Visible windows, front to back, in desktop coordinates.
    windows: Vec<WindowInfo>,
    /// The mouse pointer as the monitors froze.
    /// Boxed, so an open session stays small beside the other phases.
    pointer: Option<Box<crate::pointer::Snapshot>>,
    /// Windows: the frozen screens on show under the overlays, or `None`
    /// when they could not be shown and the overlays lie over the live
    /// desktop until their images arrive.
    #[cfg(target_os = "windows")]
    freeze: Option<crate::freeze::Freeze>,
}

// Windows' session also holds its frozen screens, which takes it over
// clippy's limit. There is one Phase per app, so its size does not matter.
#[cfg_attr(target_os = "windows", allow(clippy::large_enum_variant))]
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    /// A capture was started and the monitors are being frozen.
    Opening {
        id: u64,
        chooser: bool,
        /// When the claim was made, so one whose capture never finished is
        /// let go ([`clear_stale`]).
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

/// The last region the user dragged, for "Repeat last region": the monitor
/// it was on and the rectangle in that monitor's image pixels.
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

/// The monitor a remembered region belongs to, among those connected now:
/// the one with the same name, else the one at the same index, as long as
/// its size is unchanged (the region would not mean the same place on a
/// monitor that was swapped or switched resolution).
pub fn find_monitor<'a>(
    wanted: &MonitorInfo,
    monitors: &'a [MonitorInfo],
) -> Option<&'a MonitorInfo> {
    let same_size = |m: &&MonitorInfo| m.width == wanted.width && m.height == wanted.height;
    monitors
        .iter()
        .filter(same_size)
        .find(|m| m.name == wanted.name)
        .or_else(|| {
            monitors
                .iter()
                .filter(same_size)
                .find(|m| m.index == wanted.index)
        })
}

/// Captures the last dragged region again, as the screen looks now, with
/// its monitor's scale factor and the mouse pointer in it.
pub fn capture_last_region(
    app: &AppHandle,
) -> Result<(RgbaImage, f64, Option<CapturedPointer>), String> {
    let last = app
        .state::<LastRegionState>()
        .lock()
        .clone()
        .ok_or("Capture a region first, then this captures the same area again.")?;
    let monitors = screen::monitors()?;
    let monitor = find_monitor(&last.monitor, &monitors)
        .ok_or("The monitor the last region was on is no longer connected.")?;
    let snapshot = crate::pointer::snapshot();
    let image = screen::capture_monitor(monitor.index)?;
    let region = capture::crop(&image, last.rect).ok_or("the last region is off screen")?;
    let pointer = snapshot.and_then(|snapshot| {
        snapshot.place_on_monitor(monitor, image.dimensions(), Some(last.rect))
    });
    Ok((region, monitor.scale_factor, pointer))
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);
static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);

/// A label no overlay has had, so a window on its way out is never
/// mistaken for the one that replaced it.
fn next_label() -> String {
    format!(
        "{LABEL_PREFIX}{}",
        NEXT_WINDOW.fetch_add(1, Ordering::Relaxed)
    )
}

/// A hidden overlay with its page already loaded, in place on a monitor
/// and waiting for the next selection.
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

/// How long after startup or a selection the spares are made, so making
/// them does not compete with what the user is waiting for.
const PREWARM_DELAY: Duration = Duration::from_millis(400);

/// Gets a spare overlay ready on every monitor, shortly and off this
/// thread. Call at startup and whenever a selection has used the spares.
pub fn prewarm_later(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(PREWARM_DELAY);
        prewarm(&app);
    });
}

fn prewarm(app: &AppHandle) {
    static PREWARMING: Mutex<()> = Mutex::new(());

    // On Wayland the desktop's own portal picks the area; no overlay shows.
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return;
    }
    let _one_at_a_time = PREWARMING.lock().unwrap_or_else(|p| p.into_inner());
    // Not under a selection: loading a page would make it stutter, and the
    // selection asks for new spares when it ends.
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

    // A monitor that was unplugged or changed leaves its spare misplaced.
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

/// True while a selection is starting or on screen.
pub fn is_open(app: &AppHandle) -> bool {
    app.try_state::<OverlayState>()
        .is_some_and(|state| !matches!(*state.lock(), Phase::Idle))
}

/// Claims a new session before its capture thread starts.
pub fn begin(app: &AppHandle, chooser: bool) -> Option<u64> {
    app.state::<OverlayState>().lock().begin(chooser)
}

impl Session {
    /// Opened by Capture region with Settings → Capture's toolbar on: the
    /// only All-in-one overlay that starts empty, as the action asks
    /// (`actions.rs` restores the last region for every other chooser).
    fn region_shortcut(&self) -> bool {
        self.all_in_one && !self.restore_region
    }

    /// The starting selection, if this session restores it on this display.
    fn initial_region(&self, label: &str, last: &LastRegionState) -> Option<Rect> {
        if !self.restore_region {
            return None;
        }
        let frame = self.frames.get(label)?;
        // Match against every frozen monitor so only the right one offers it.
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

    /// Whether the area held last is on another overlay than `label`.
    fn held_elsewhere(&self, label: &str) -> bool {
        self.holders.last().is_some_and(|holder| holder != label)
    }

    /// Records that overlay `label` now holds an area, or no longer does.
    fn hold(&mut self, label: &str, held: bool) {
        self.holders.retain(|holder| holder != label);
        if held {
            self.holders.push(label.to_owned());
        }
    }

    /// Marks `label`'s overlay opaque if this session owns it and it has not
    /// been marked yet. Returns `Ok(true)` on the first transition, `Ok(false)`
    /// when already opaque, and `Err` for a window outside this session.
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

    /// Whether this is a claim still freezing the monitors at `now`, long
    /// after any capture would have finished: the capture is stuck, and
    /// the claim would turn every later start away.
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

/// How long monitors may take to freeze before the claim is let go.
const STALE_OPENING: Duration = Duration::from_secs(10);

/// Whether an open session `age` old, whose overlays are `visible`, can no
/// longer be seen or finished. Overlays still being shown are given until
/// their pages had time to respond.
fn abandoned(age: Duration, visible: &[bool]) -> bool {
    age > READY_TIMEOUT + Duration::from_secs(1) && !visible.contains(&true)
}

/// Lets go of a selection nobody can see or finish, so a new capture can
/// start: a claim whose monitors never froze, or a session whose overlays
/// are all gone or hidden. Without this every later start, from the tray,
/// the hub or a shortcut, was turned away with nothing on screen until
/// Grab-it restarted. Returns true when it let one go.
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
    // Read without the lock: asking a window blocks on the main thread.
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

/// Dismisses only the chooser claimed by an earlier invocation.
pub fn cancel_chooser(app: &AppHandle) -> bool {
    // The chooser's shortcut during the tick closes it, as it would the chooser.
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

/// Freezes every monitor and shows an overlay on each. Expects a claim
/// from [`begin`], and releases it when the overlay cannot be shown.
/// `all_in_one` gives the overlay its mode toolbar; `restore_region` seeds
/// that toolbar with the last region instead of starting empty.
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
    // The windows are listed beside the capture, not ahead of it, so the
    // overlay waits only for the slower of the two. Both are done before an
    // overlay takes the focus from the window the user was in.
    let started = Instant::now();
    let listing = std::thread::spawn(move || {
        let listed = screen::desktop();
        trace(format_args!("windows listed in {:?}", started.elapsed()));
        listed
    });
    // Windows: read ahead of the frozen screens, which the pointer is over
    // once they show.
    #[cfg(target_os = "windows")]
    let pointer = crate::pointer::snapshot().map(Box::new);
    #[cfg(target_os = "windows")]
    let (captured, freeze) = freeze_monitors(app);
    #[cfg(not(target_os = "windows"))]
    let captured = screen::capture_monitors();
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
        // A choice made before the overlay opens, such as Scrolling capture's.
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
    // The overlay on the display the pointer is on is shown last, so it
    // takes the keyboard.
    let mut pointer_label = None;
    let cursor = app.cursor_position().ok().map(|p| (p.x, p.y));
    let available = app.available_monitors().unwrap_or_default();
    let frame_count = frames.len();
    for (monitor, image) in frames {
        let (position, size) = if cfg!(target_os = "windows") {
            // xcap supplies the physical pixel rectangle of the frozen
            // image. Windows display names differ between xcap and Tao.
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

    // Spares left over sit where no monitor is any more.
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
            // Its page has been waiting for this. One that is still loading
            // misses it, and asks for the selection itself once it is up.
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
        // Shown last, so it is the key window and a key press reaches the
        // overlay the user is looking at.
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

/// Windows: freezes every monitor with its frozen screen on show
/// ([`crate::freeze`]). If that fails the monitors are still captured, and
/// the overlays open over the live desktop.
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

/// Smoke-test builds (the `e2e` feature): no frozen screen. freeze.rs reads
/// the screen itself, so the monitors go through [`screen`], where the
/// fixture stands in for them, and the overlays open over the live desktop.
#[cfg(all(target_os = "windows", feature = "e2e"))]
#[allow(clippy::type_complexity)]
fn freeze_monitors(
    _app: &AppHandle,
) -> (
    Result<Vec<(MonitorInfo, RgbaImage)>, String>,
    Option<crate::freeze::Freeze>,
) {
    // Named so the frozen-screen code still counts as used in this build.
    let _ = crate::freeze::capture_monitors;
    (screen::capture_monitors(), None)
}

/// How often the pointer is checked for a move to another display's
/// overlay: a frame at 60 Hz.
#[cfg(target_os = "macos")]
const FOLLOW_INTERVAL: Duration = Duration::from_millis(16);

/// macOS: while session `id` is open, gives the overlay under the pointer
/// the focus as the pointer moves from display to display
/// ([`crate::panel::focus_under_pointer`]), so the crosshair, loupe and
/// window highlight follow it.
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

/// Windows and Linux send pointer moves to the window under the pointer,
/// focused or not.
#[cfg(not(target_os = "macos"))]
fn follow_pointer(_app: &AppHandle, _id: u64) {}

/// Prints how long the steps of opening an overlay took, when
/// `GRAB_IT_TRACE_OVERLAY` is set.
fn trace(message: std::fmt::Arguments<'_>) {
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("GRAB_IT_TRACE_OVERLAY").is_some()) {
        eprintln!("Grab-it overlay: {message}");
    }
}

/// Starts encoding `image` for the page on its own thread, so the page's
/// request for it finds it done or nearly done, and the main thread never
/// encodes.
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

/// `image` as the overlay's page is sent it: an uncompressed 32-bit `BI_RGB`
/// BGRA BMP on macOS (where ImageIO decodes it in ~6–7 ms vs ~21–26 ms for
/// V5 `BI_BITFIELDS` and ~100 ms for PNG), and a fast-encoded PNG elsewhere
/// until BMP is verified on WebView2 and WebKitGTK.
pub fn encode_for_page(image: &RgbaImage) -> Result<Vec<u8>, String> {
    // The bench's `png` switch sends a PNG on macOS too, for an A/B.
    if cfg!(target_os = "macos") && !bench_switch("png") {
        encode_bmp(image)
    } else {
        encode_png(image)
    }
}

/// `image` as an uncompressed 32-bit top-down BGRA BMP (`BITMAPINFOHEADER`,
/// `BI_RGB`). The frozen image only travels to the page, so nothing is gained
/// by compressing it, and standard `BI_RGB` 32-bit BGRA takes the fastest
/// native decode path in macOS ImageIO (~3.5× faster than `BITMAPV5HEADER`
/// `BI_BITFIELDS`).
fn encode_bmp(image: &RgbaImage) -> Result<Vec<u8>, String> {
    const FILE_HEADER: u32 = 14;
    const INFO_HEADER: u32 = 40;
    const OFFSET: u32 = FILE_HEADER + INFO_HEADER;
    /// `BI_RGB`: uncompressed 32-bit BGRA.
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
    // Negative: the first row is the top one.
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
    bmp.extend_from_slice(&1u16.to_le_bytes()); // planes
    bmp.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
    bmp.extend_from_slice(&BI_RGB.to_le_bytes());
    bmp.extend_from_slice(&data_size.to_le_bytes());
    bmp.extend_from_slice(&2835u32.to_le_bytes()); // 72 dpi, in pixels per metre
    bmp.extend_from_slice(&2835u32.to_le_bytes());
    bmp.extend_from_slice(&[0; 8]); // palette: none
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

/// `image` as PNG, compressed lightly with `fdeflate` + adaptive filtering
/// (smaller and faster to encode on desktop screenshots than `NoFilter`).
fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    capture::encode_png_fast(image).map_err(|err| err.to_string())
}

/// How long an overlay's page may take to respond.
const READY_TIMEOUT: Duration = Duration::from_millis(if cfg!(target_os = "windows") {
    4000
} else {
    1500
});

/// Shows and focuses an overlay that is still hidden. On macOS transparency
/// is reset before showing so a prewarmed spare always starts see-through, and
/// it takes the keyboard without activating Grab-it ([`crate::panel`]).
fn reveal(window: &WebviewWindow) -> tauri::Result<()> {
    if !window.is_visible()? {
        #[cfg(target_os = "macos")]
        set_window_opaque(window, false)?;
        window.show()?;
        #[cfg(target_os = "macos")]
        crate::panel::focus(window)?;
        #[cfg(not(target_os = "macos"))]
        window.set_focus()?;
    }
    Ok(())
}

/// Deals with a session `id` whose pages have had their time (a script
/// error, a stalled image), so it is not left holding the claim.
///
/// On X11 show any remaining overlays so errors can be seen. On Windows
/// leave stalled overlays hidden. On macOS end the selection if a page
/// never came up, as the windows are already taking input.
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

/// Where to put a monitor's overlay, in physical pixels.
///
/// xcap and Tauri may report positions in different units (macOS uses
/// points in xcap), so the Tauri monitor is matched by name, then by
/// physical or logical position, and finally by xcap's own numbers.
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

/// The scale of the display a monitor's overlay is placed on, to turn
/// [`placement_for`] into points on macOS. xcap's own numbers, used when
/// no Tauri monitor matches, are taken as they are.
fn placement_scale(monitor: &MonitorInfo, placements: &[tauri::Monitor]) -> f64 {
    placement_monitor(monitor, placements).map_or(1.0, tauri::Monitor::scale_factor)
}

/// The Tauri monitor that xcap's `monitor` is, by name, else by physical
/// or logical position.
fn placement_monitor<'a>(
    monitor: &MonitorInfo,
    placements: &'a [tauri::Monitor],
) -> Option<&'a tauri::Monitor> {
    let by_name = placements
        .iter()
        .find(|m| m.name().is_some_and(|name| *name == monitor.name));
    let by_position = || {
        placements.iter().find(|m| {
            let pos = m.position();
            let scale = m.scale_factor();
            (pos.x == monitor.x && pos.y == monitor.y)
                || ((f64::from(pos.x) / scale).round() as i32 == monitor.x
                    && (f64::from(pos.y) / scale).round() as i32 == monitor.y)
        })
    };
    by_name.or_else(by_position)
}

/// A display's frame, given in physical pixels at the display's own
/// `scale`, in logical points.
///
/// macOS: tao builds a monitor's physical frame from that monitor's scale,
/// but turns a physical size or position for a window back into points
/// with the scale of the screen the window is on now. Where the scales
/// differ the window lands at half or double the right place, so overlays
/// are placed in points instead. A scale that is not a positive number
/// counts as 1.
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

/// Places a window in the target monitor's physical pixel frame.
pub(crate) fn place_window(
    window: &WebviewWindow,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    scale: f64,
) -> tauri::Result<()> {
    // Moving to a different DPI on Windows can resize the window. Move it
    // first so the final size and position apply at the destination DPI.
    #[cfg(target_os = "windows")]
    window.set_position(position)?;
    // macOS resizes around the bottom-left corner. Set the size in the
    // monitor's points before placing the top-left corner.
    #[cfg(target_os = "macos")]
    let (position, size) = logical_frame(position, size, scale);
    #[cfg(not(target_os = "macos"))]
    let _ = scale;
    window.set_size(size)?;
    window.set_position(position)
}

/// Makes a hidden overlay covering a monitor and starts loading its page.
/// `position` and `size` are the monitor's frame in physical pixels at its
/// own `scale`.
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
        .title("Grab-it capture")
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .visible(false)
        .focused(true)
        // A click on an overlay that is not the key window starts a drag
        // rather than only making it key, so any display takes the first
        // drag.
        .accept_first_mouse(true);
    // See-through: on macOS the desktop shows through until the frozen
    // image arrives, and on Windows the frozen screen under it does. Take
    // focus only when the overlay is shown, since wry can activate Grab-it
    // while building a focused spare.
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let builder = builder.transparent(true).focused(false);
    // The setup toolbar's Refresh camera list opens a camera for a moment
    // to read the cameras' names.
    let builder = crate::webcam::allow_camera(builder);
    let window = builder.build()?;
    // Shown and closed in one frame: Windows otherwise fades a window in
    // and out, which over a whole screen is the desktop dimming.
    #[cfg(target_os = "windows")]
    if let Ok(hwnd) = window.hwnd() {
        crate::freeze::without_transitions(hwnd.0);
    }
    if let Err(err) = crate::webcam::enable_media_streams(&window) {
        eprintln!("Grab-it: could not let the overlay list the cameras: {err}");
    }
    // A panel, so showing it does not activate Grab-it and bring the
    // library or Settings forward from under it.
    #[cfg(target_os = "macos")]
    crate::panel::make_panel(&window)?;
    #[cfg(target_os = "macos")]
    raise_above_everything(&window)?;
    // The bench's `cap60` switch keeps WebKit's 60 fps default, for an A/B.
    #[cfg(target_os = "macos")]
    if !bench_switch("cap60") {
        render_at_display_rate(&window)?;
    }
    // Placed after the level change, so the window keeps the monitor's
    // full size, menu bar area included, and the region scale (image width
    // over viewport width) holds vertically too.
    place_window(&window, position, size, scale)?;

    let app = app.clone();
    let label = label.to_owned();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            forget(&app, &label);
        }
    });
    Ok(window)
}

/// An overlay is gone. Closed some other way than by its selection ending
/// (Alt+F4), it ends that selection; a spare is just no longer one.
fn forget(app: &AppHandle, label: &str) {
    app.state::<SpareState>()
        .lock()
        .retain(|spare| spare.label != label);
    let _ = take_session(app, |s| s.frames.contains_key(label), |_| true);
}

/// macOS: `always_on_top` puts the overlay at the floating level, under the
/// menu bar, the Dock, notification banners, pop-up menus and other apps'
/// floating panels, which would then draw over the frozen image. Lift it
/// above all of them, and let it show over full-screen apps on any Space.
#[cfg(target_os = "macos")]
fn raise_above_everything(window: &WebviewWindow) -> tauri::Result<()> {
    /// `NSScreenSaverWindowLevel` (1000). The menu bar is at 24, its status
    /// items at 25, pop-up menus at 101 and notification banners below the
    /// screen saver level.
    const SCREEN_SAVER_LEVEL: isize = 1000;
    /// `NSWindowCollectionBehaviorCanJoinAllSpaces | FullScreenAuxiliary`.
    const ALL_SPACES: usize = 1 | (1 << 8);

    let target = window.clone();
    // AppKit windows may only be changed on the main thread. Queued ahead of
    // the position and size changes, which go through the same event loop.
    window.run_on_main_thread(move || {
        let Ok(ns_window) = target.ns_window() else {
            return;
        };
        let ns_window = ns_window.cast::<objc2::runtime::AnyObject>();
        if ns_window.is_null() {
            return;
        }
        // SAFETY: `ns_window` is this window's live NSWindow, used on the
        // main thread; both selectors take an NSInteger / NSUInteger.
        unsafe {
            let _: () = objc2::msg_send![ns_window, setLevel: SCREEN_SAVER_LEVEL];
            let _: () = objc2::msg_send![ns_window, setCollectionBehavior: ALL_SPACES];
        }
    })
}

/// macOS: WebKit draws a page at most 60 times a second by default, even on
/// a 120 Hz ProMotion display, so a selection dragged with a 120 Hz pointer
/// moved in steps behind the cursor. The overlay is told to keep up with
/// the display instead. The switch is WebKit's internal "Prefer Page
/// Rendering Updates near 60fps" feature; where a WebKit does not have it,
/// nothing changes.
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
        // SAFETY: `web_view` is this window's live WKWebView, used on the
        // main thread, where `with_webview` runs. The private selectors are
        // only sent after checking they exist; `_features` is an NSArray of
        // `_WKFeature`, each with an NSString `key`.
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

/// macOS: makes the app that was active when `session` opened active
/// again, in case something activated Grab-it meanwhile
/// ([`crate::panel::reactivate`]). Elsewhere the window manager gives the
/// focus back itself.
fn give_back_focus(app: &AppHandle, session: &Session) {
    #[cfg(target_os = "macos")]
    if let Some(pid) = session.previous_app {
        crate::panel::reactivate(app, pid);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, session);
}

/// Ends the selection: takes its session and removes its overlays, giving
/// the focus back first when `give_back` says so for the session.
fn take_session(
    app: &AppHandle,
    matches: impl FnOnce(&Session) -> bool,
    give_back: impl FnOnce(&Session) -> bool,
) -> Option<Session> {
    let session = take_open_session(app, matches)?;
    dismiss(app, &session, give_back(&session));
    Some(session)
}

/// Takes the open session if it `matches`, leaving its windows up: the
/// caller dismisses them. Taken before the windows go, so their
/// `Destroyed` events find nothing.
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

/// How long the toolbar's tick holds the overlay after a capture, once the
/// copy and save have started.
const TICK_HOLD: Duration = Duration::from_millis(1300);

/// Whether a finish shows the toolbar's tick: Settings → Capture's Show a
/// tick is on, the overlay has the toolbar, and the capture is done at
/// once without opening the editor (a screenshot, text or a colour).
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

/// A finished session kept on screen for the toolbar's tick, so a new
/// start or the chooser's shortcut can dismiss it first, and the delayed
/// dismiss knows when it already went.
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

    /// Holds `item`, giving back any held before it, and its id.
    fn hold(&mut self, item: T) -> (u64, Option<T>) {
        self.next += 1;
        let before = self.held.replace((self.next, item)).map(|(_, item)| item);
        (self.next, before)
    }

    /// Lets the held item go now, for a new start or the chooser's shortcut.
    fn release(&mut self) -> Option<T> {
        self.held.take().map(|(_, item)| item)
    }

    /// Lets the item held as `id` go, if nothing released it before.
    fn release_if(&mut self, id: u64) -> Option<T> {
        match &self.held {
            Some((held, _)) if *held == id => self.release(),
            _ => None,
        }
    }
}

/// The session held for the tick, with whether its dismiss gives the
/// focus back.
static TICK_HELD: Mutex<TickHold<(Session, bool)>> = Mutex::new(TickHold::new());

fn tick_held() -> std::sync::MutexGuard<'static, TickHold<(Session, bool)>> {
    TICK_HELD.lock().unwrap_or_else(|p| p.into_inner())
}

/// About a frame at 30 Hz or faster: long enough for hidden windows to
/// leave the screen before it is grabbed.
pub(crate) const OFF_SCREEN_WAIT: Duration = Duration::from_millis(50);

/// Dismisses a session held for the tick at once, ahead of a new start:
/// before the screens are grabbed, which would show the old overlay, and
/// without giving the focus back, as the new overlay takes it. Its
/// windows are hidden first, since destroying them is not in step with
/// the compositor. Returns whether one was held.
///
/// It does not wait for the windows to leave the screen: this runs on the
/// main thread, whose event loop has to turn before the platform shows
/// the change. A start that released a hold waits [`OFF_SCREEN_WAIT`] on
/// its capture thread instead, before anything is grabbed.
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

/// Dismisses `session`'s windows once the tick has shown for [`TICK_HOLD`],
/// unless a new start or the chooser's shortcut dismissed it before.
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
    // Record setup's microphone stops with its overlay.
    crate::audio::stop_setup_level();
    // Before the windows go, so an active Grab-it does not move the focus
    // to another of its windows on the way.
    if give_back {
        give_back_focus(app, session);
    }
    // Ahead of the overlays, which show the same picture: the other way
    // round the screen would flash to it without its tint.
    #[cfg(target_os = "windows")]
    if let Some(freeze) = &session.freeze {
        freeze.close();
    }
    for (label, frame) in &session.frames {
        #[cfg(not(target_os = "macos"))]
        let _ = frame;
        if let Some(window) = app.get_webview_window(label) {
            // Order out and reset to transparent before destroying an opaque
            // macOS overlay, so tearing down the webview cannot flash black.
            #[cfg(target_os = "macos")]
            if frame.opaque {
                let _ = window.hide();
                let _ = set_window_opaque(&window, false);
            }
            let _ = window.destroy();
        }
    }
    // A page is not reused, so the next selection starts from a clean one.
    prewarm_later(app);
}

/// A window the overlay can highlight, relative to the overlay's monitor in
/// the monitor's own units (`monitorWidth` by `monitorHeight`).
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
    /// Opened by All-in-one: show the mode toolbar.
    pub all_in_one: bool,
    /// Opened by Capture region with its toolbar on, not by Capture &
    /// record…: a click on bare desktop still captures the display.
    pub region_shortcut: bool,
    /// What the toolbar has chosen so far on another monitor, for a page
    /// that loads after the choice was made.
    pub choice: Option<Choice>,
    pub monitor_width: u32,
    pub monitor_height: u32,
    /// The frozen image's width in its own pixels, for sizes shown before
    /// the image itself has arrived.
    pub image_width: u32,
    /// Front to back.
    pub windows: Vec<OverlayWindow>,
    /// How far down the monitor the menu bar or a camera notch reaches, as
    /// a share of its height (0 to 0.2): the hint goes below it.
    pub top_inset: f64,
    /// The last region captured, in this monitor's frozen image pixels,
    /// when it was on this monitor. Only an All-in-one overlay gets one: it
    /// starts with the region selected.
    pub last_region: Option<Rect>,
    /// The pointer was on this monitor when the page asked: the Record
    /// overlay's setup toolbar shows here, and Screen starts picked here.
    pub pointer_here: bool,
    /// Where the recording toolbar would open on this monitor, as the
    /// centre of its pill in the page's CSS pixels: the setup toolbar opens
    /// centred on it. `None` when the monitor cannot be told.
    pub bar_centre: Option<crate::record_bar::CssPoint>,
    /// The monitor's name, shown when Screen records it.
    pub monitor_name: String,
    /// Scrolling capture: the Who scrolls? card the user picked last was
    /// Me. The guide starts on it.
    pub scroll_by_hand: bool,
    /// The area held last is on another display, so Scroll's guide shows
    /// there instead. Asked again on each `HOLD_EVENT`.
    pub held_elsewhere: bool,
    /// Settings → Capture's Show a tick in the toolbar after a capture: the
    /// toolbar shows a tick and the result before the overlay closes.
    pub toolbar_tick: bool,
    /// Settings → Capture's Copy to clipboard: the tick says Copied only
    /// when a screenshot was copied.
    pub copy_to_clipboard: bool,
}

/// The last region as a starting selection for an overlay on `monitor`
/// whose frozen image is `image_size`: in that image's pixels, or `None`
/// when it was on another monitor or no longer fits on this one.
///
/// The region's monitor is found among every frozen monitor (`monitors`),
/// as Repeat last region finds it, so a name match on one monitor wins over
/// an index match on another and only one overlay offers it.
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
    // Cut short by the edge, it would not be the same region any more.
    (clipped == last.rect).then_some(clipped)
}

/// On macOS, how much of a window that is cut off by its monitor's edge has
/// to show, across and down in points, for the overlay to offer it there.
/// AeroSpace hides the windows of other workspaces by moving them into a
/// corner of the screen with a pixel or so left on it, and the window
/// server still lists them as on screen. Elsewhere any part will do.
const MIN_VISIBLE: u32 = if cfg!(target_os = "macos") { 16 } else { 1 };

/// Whether a window whose part on a monitor is `visible`, out of `whole`,
/// shows enough there to be picked: all of it, or at least `min` across
/// and down.
fn shows_enough(visible: Rect, whole: Rect, min: u32) -> bool {
    visible == whole || (visible.width >= min && visible.height >= min)
}

/// Windows that show on `monitor`, moved to the monitor's origin.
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

/// Converts a window's monitor-relative rect into frozen image pixels.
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

/// What the user picked in an overlay.
#[derive(Debug, Clone, PartialEq, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Selection {
    /// A dragged region in the overlay's CSS pixels, with the overlay's
    /// viewport width to derive the scale.
    #[serde(rename_all = "camelCase")]
    Region {
        rect: CssRect,
        viewport_width: f64,
        /// The selected window, when confirming its held recording area.
        #[serde(default)]
        window_id: Option<u32>,
    },
    /// A window from [`OverlayInfo::windows`].
    Window { id: u32 },
    /// A clicked point in the overlay's CSS pixels, for picking a colour.
    #[serde(rename_all = "camelCase")]
    Point { x: f64, y: f64, viewport_width: f64 },
    /// Every frozen monitor, stitched. Only All-in-one's Screen mode
    /// sends it.
    Screen,
}

/// What an All-in-one overlay's toolbar chose, sent with its selection.
/// An overlay opened for one mode has no toolbar, and this is ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    pub intent: Option<Intent>,
    pub mode: Option<CaptureMode>,
    /// The Timer: how long to wait, with the overlay closed, before the
    /// chosen area is captured as it looks then.
    pub delay_seconds: Option<u64>,
    /// Scroll: the user scrolls by hand instead of Grab-it scrolling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scroll_by_hand: Option<bool>,
}

/// The longest Timer the toolbar offers.
const MAX_DELAY_SECONDS: u64 = 10;

/// What a finished selection is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Resolved {
    intent: Intent,
    mode: CaptureMode,
    /// Only screenshots wait: text, colours and recordings start at once.
    delay: Option<Duration>,
}

/// The session's own intent and mode, or in an All-in-one overlay the ones
/// its toolbar chose.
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

/// Whether finishing with `selection` opens the editor straight away: a
/// screenshot taken now, with After capture set to open it. The editor
/// makes Grab-it the active app on purpose, so the app the user was in is
/// not given the focus back first, only to lose it again.
fn opens_editor(
    intent: Intent,
    delay: Option<Duration>,
    selection: &Selection,
    after_capture: AfterCapture,
) -> bool {
    let screenshot = match selection {
        // Screen always saves a screenshot.
        Selection::Screen => true,
        Selection::Point { .. } => false,
        Selection::Region { .. } | Selection::Window { .. } => intent == Intent::Capture,
    };
    screenshot && delay.is_none() && after_capture == AfterCapture::Editor
}

/// Every frozen monitor joined into one image, following the desktop
/// layout, with the editor scale for the combined image.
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

/// The image pixel under a point in the overlay's CSS pixels, clamped to
/// the image so a click on the very edge still lands on a pixel.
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

/// What this overlay is to show, or `None` for a spare with no selection
/// yet: its page then waits for [`START_EVENT`].
#[tauri::command]
#[specta::specta]
pub fn overlay_info(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, OverlayState>,
    last: State<'_, LastRegionState>,
) -> Option<OverlayInfo> {
    // Read before the session is locked, so the two locks are never nested.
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

/// Whether the user picked Me as who scrolls last time, from settings.json.
fn remembered_scroll_by_hand(app: &AppHandle) -> bool {
    app.try_state::<crate::commands::SettingsState>()
        .is_some_and(|state| crate::commands::lock(&state).get().scroll_by_hand)
}

/// How far down `window`'s monitor the menu bar or a notch reaches, as a
/// share of the monitor's height. The work area leaves out a menu bar that
/// is showing; a notch is read from macOS, since it stays when the menu bar
/// hides.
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

/// The camera notch's height in points, or 0 without one.
#[cfg(target_os = "macos")]
fn notch_height(window: &WebviewWindow) -> f64 {
    use objc2::{
        Encode, Encoding,
        runtime::{AnyObject, Bool},
    };

    /// `NSEdgeInsets`: top, left, bottom, right.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct EdgeInsets {
        top: f64,
        left: f64,
        bottom: f64,
        right: f64,
    }
    // SAFETY: four doubles, laid out as AppKit's NSEdgeInsets.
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
    // SAFETY: `ns_window` is this window's live NSWindow. Commands that are
    // not async run on the main thread, where AppKit may be used.
    // `safeAreaInsets` (macOS 12) is only asked for when the screen has it.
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

/// The frozen monitor image, as [`encode_for_page`] wrote it. Off the main
/// thread: it may wait for the encoder, and the overlay must keep following
/// the pointer.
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
    // Waited for without the lock, so the selection can end meanwhile.
    let encoded = encoded.wait().clone()?;
    Ok(tauri::ipc::Response::new(encoded))
}

/// The page is ready to be shown: on X11 with its frozen image, on Windows
/// as soon as it knows what to show, the frozen screen being on show under
/// it. On Windows wait for every page before showing the overlays.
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

/// Corrects a spare's bounds while it is still hidden, on the window thread.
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
    // A move can dispatch WM_DPICHANGED inside SetWindowPos. If that
    // changed the size, apply the full rect again at the destination DPI.
    for _ in 0..2 {
        // SAFETY: this is the hidden borderless window's live HWND, and
        // the reveal runs on the thread that owns it.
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

/// The All-in-one toolbar on one monitor changed its mode or Timer: keep
/// it for the session and tell every other overlay, so each toolbar shows
/// it and a selection on any monitor finishes with it.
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
    // Sent without the lock held.
    for label in others {
        if let Err(err) = window.emit_to(label.as_str(), CHOICE_EVENT, choice) {
            eprintln!("Grab-it: could not share the capture mode: {err}");
        }
    }
    Ok(())
}

/// This overlay now holds an area, or let it go. Tells every overlay, which
/// then asks [`overlay_held_elsewhere`], so only one shows Scroll's guide.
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
    // Sent without the lock held. Every page hears an event whatever its
    // target, so each asks for its own answer.
    if let Err(err) = window.emit(HOLD_EVENT, ()) {
        eprintln!("Grab-it: could not share the held area: {err}");
    }
    Ok(())
}

/// Whether the area held last is on another display than this overlay's,
/// so its Scroll guide stays hidden.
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
pub fn overlay_cancel(app: AppHandle, window: WebviewWindow) {
    let _ = take_session(&app, |s| s.frames.contains_key(window.label()), |_| true);
}

/// The Scrolling capture page on the docs site.
pub const SCROLL_DOCS_URL: &str = "https://kerwincarpede.github.io/grab-it/capture/scrolling/";

/// The scrolling capture guide's docs link: closes the overlays, as Cancel
/// does, and opens the Scrolling capture page in the browser.
#[tauri::command]
#[specta::specta]
pub fn overlay_scroll_docs(app: AppHandle, window: WebviewWindow) {
    use tauri_plugin_opener::OpenerExt;
    let _ = take_session(&app, |s| s.frames.contains_key(window.label()), |_| true);
    if let Err(err) = app.opener().open_url(SCROLL_DOCS_URL, None::<&str>) {
        eprintln!("Grab-it: could not open the scrolling capture docs: {err}");
    }
}

/// Tab in a bare Region capture: the session takes Capture & record's
/// toolbar, so the choice it makes from here is honoured as All-in-one's.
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

/// Closes the overlays and saves the selection. An All-in-one overlay
/// sends the `choice` its toolbar made with it; with a Timer, the area is
/// captured live once the overlays are gone and the time is up.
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
    // With the tick, the copy and save start now and the windows stay up
    // for the tick, then go.
    let result = finish_session(&window, &app, &session, selection, choice);
    if hold {
        dismiss_after_tick(app, session, give_back);
    }
    result
}

/// The rest of [`overlay_finish`], with the session taken.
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
    // An overlay opened for Scroll alone may never share a choice: it
    // starts with the card picked last.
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
        // Screen is a mode of its own: it always saves a screenshot.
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
                *app.state::<LastRegionState>().lock() = Some(LastRegion {
                    monitor: frame.monitor.clone(),
                    rect: pixels,
                });
                if let Some(delay) = delay {
                    // The same area as Repeat last region captures, live.
                    actions::start_after(&app, actions::Action::Repeat, delay);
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
                    let snapshot = crate::pointer::snapshot();
                    match screen::capture_window(id) {
                        Ok(image) => actions::finish(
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
        // Handled above.
        Selection::Screen => Err("the selection is empty".into()),
    }
}

/// A window as it looked when the screen froze. A window that spills onto
/// another monitor is captured on its own through xcap instead.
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

// The overlay bench: with `GRAB_IT_OVERLAY_BENCH` set (even to ""), the
// overlay's page replays a hover and a drag and reports their timings to
// stderr. See docs/analysis/capture-overlay-performance.md. Without it,
// every command below returns at once and nothing is logged.

/// The bench's comma-separated switches, when `GRAB_IT_OVERLAY_BENCH` is
/// set. Read once, so an overlay without it pays a single check.
fn bench_config() -> Option<&'static str> {
    static CONFIG: OnceLock<Option<String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| std::env::var("GRAB_IT_OVERLAY_BENCH").ok())
        .as_deref()
}

/// The bench is on with `name` among its switches.
fn bench_switch(name: &str) -> bool {
    bench_config().is_some_and(|config| has_switch(config, name))
}

/// `name` is one of the comma-separated switches in `config`.
fn has_switch(config: &str, name: &str) -> bool {
    config.split(',').any(|switch| switch.trim() == name)
}

/// `page` with a `bench` flag on its route when the bench is `on`, so the
/// page knows without asking the backend.
fn with_bench_flag(page: &str, on: bool) -> String {
    if !on {
        return page.to_owned();
    }
    let separator = if page.contains('?') { '&' } else { '?' };
    format!("{page}{separator}bench")
}

/// The bench's switches, or nothing when `GRAB_IT_OVERLAY_BENCH` is not set.
#[tauri::command]
#[specta::specta]
pub fn overlay_bench_config() -> Option<String> {
    bench_config().map(str::to_owned)
}

/// Prints one line of the bench's report to stderr as `BENCH <line>`. On
/// macOS a `BENCHCPU` line follows with the CPU time WindowServer, WebKit's
/// GPU process and the app have spent so far, so each phase can be costed
/// on its own. Async: `ps` would otherwise hold up the main thread for tens
/// of milliseconds, right as the next phase starts.
#[tauri::command(async)]
#[specta::specta]
pub fn overlay_bench_log(line: String) {
    if bench_config().is_none() {
        return;
    }
    // One report line per call, whatever the page sent.
    eprintln!("BENCH {}", line.replace(['\r', '\n'], " "));
    #[cfg(target_os = "macos")]
    if let Some(cpu) = bench_cpu() {
        eprintln!("BENCHCPU {cpu}");
    }
}

/// Whether an overlay should switch its `NSWindow` to opaque once its frozen
/// image is painted: on macOS, unless the overlay bench disabled opacity
/// (`noopaque`) or hid the frozen image (`noimage`).
fn should_make_opaque(is_macos: bool, bench: Option<&str>) -> bool {
    is_macos
        && !bench
            .is_some_and(|config| has_switch(config, "noopaque") || has_switch(config, "noimage"))
}

/// macOS: marks this overlay's window opaque once its frozen image has been
/// decoded and painted, so WindowServer stops alpha-blending it over the live
/// desktop. Does nothing on other platforms, or when the bench disables it.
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

/// macOS: switches `window` to opaque on the main thread if `session_id` is
/// still open and still owns `window`.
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

/// macOS: queues an opacity or transparency change for `window` on the main
/// thread.
#[cfg(target_os = "macos")]
fn set_window_opaque(window: &WebviewWindow, opaque: bool) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        apply_window_opaque(&target, opaque);
    })
}

/// macOS: sets `window`'s `NSWindow` opaque with a black background once the
/// frozen image is painted, or transparent with a clear background before
/// showing or when resetting a window. Call on the main thread.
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
    // SAFETY: `ns_window` is this window's live NSWindow, used on the main
    // thread. `blackColor` and `clearColor` return shared NSColors;
    // `isVisible`, `setBackgroundColor:` and `setOpaque:` are documented
    // NSWindow methods.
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

/// The CPU time spent so far, as `ws=<s> gpu=<s> app=<s>`, from `ps`.
#[cfg(target_os = "macos")]
fn bench_cpu() -> Option<String> {
    let out = std::process::Command::new("ps")
        .args(["-axo", "pid=,etime=,time=,comm="])
        .output()
        .ok()?;
    let rows = parse_ps(&String::from_utf8_lossy(&out.stdout));
    Some(cpu_summary(&rows, std::process::id()))
}

/// One process as `ps -axo pid=,etime=,time=,comm=` lists it.
#[cfg(any(target_os = "macos", test))]
struct PsRow {
    pid: u32,
    /// Seconds since it started.
    age: f64,
    /// CPU seconds it has used.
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

/// `ps`'s `[[dd-]hh:]mm:ss[.ff]` in seconds.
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

/// CPU seconds of WindowServer, of the WebKit GPU processes no older than
/// the app `me` (so another app's webviews are left out), and of the app.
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
        // Letting go hands the guide back to the area still held.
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
        // Still being shown: its windows may not be visible yet.
        assert!(!abandoned(Duration::from_millis(200), &[false, false]));
        assert!(!abandoned(late, &[true, false]));
        assert!(abandoned(late, &[false, false]));
        // Every window gone.
        assert!(abandoned(late, &[]));
    }

    #[test]
    fn a_new_start_releases_the_tick_hold_and_the_late_dismiss_does_nothing() {
        let mut hold = TickHold::new();
        let (first, before) = hold.hold("first");
        assert_eq!(before, None);
        // A new start (or the chooser's shortcut) dismisses it at once.
        assert_eq!(hold.release(), Some("first"));
        assert_eq!(hold.release(), None);
        // Its delayed dismiss then finds nothing, even with another held.
        let (second, _) = hold.hold("second");
        assert_eq!(hold.release_if(first), None);
        assert_eq!(hold.release_if(second), Some("second"));
        assert_eq!(hold.release_if(second), None);
        // A hold over a hold gives the older one back to dismiss.
        hold.hold("third");
        assert_eq!(hold.hold("fourth").1, Some("third"));
    }

    #[test]
    fn the_tick_holds_only_a_toolbar_capture_done_at_once() {
        let at_once = None;
        for intent in [Intent::Capture, Intent::Text, Intent::Colour] {
            assert!(holds_for_tick(true, true, intent, at_once, false));
        }
        // Setting off, no toolbar, a Timer, the editor, a recording or a scroll.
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
        // AeroSpace's parked window: a corner pixel or so of it shows.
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
        // A small window that shows in full is offered however small.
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
        // Quick Access and nothing show no Grab-it window that wants the focus.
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
        // A Timer captures the user's own app live first.
        let timer = Some(Duration::from_secs(3));
        assert!(!opens_editor(Intent::Capture, timer, &region, editor));
        // Text, colours and recordings never open the editor.
        assert!(!opens_editor(Intent::Text, None, &region, editor));
        assert!(!opens_editor(Intent::Colour, None, &point, editor));
        assert!(!opens_editor(Intent::Record, None, &region, editor));
    }

    #[test]
    fn monitor_units_scale_to_image_pixels() {
        // macOS: a 1440x900 point monitor frozen at 2880x1800 pixels.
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
        // A BITMAPINFOHEADER: BI_RGB 32-bit BGRA is the native fast path on all platforms.
        assert_eq!(u32_at(&bmp, 14), 40);
        assert_eq!(u32_at(&bmp, 18), 3);
        // Negative height: the rows run top to bottom.
        assert_eq!(u32_at(&bmp, 22) as i32, -2);
        assert_eq!(u16::from_le_bytes([bmp[28], bmp[29]]), 32);
        assert_eq!(u32_at(&bmp, 30), 0, "BI_RGB");
        assert_eq!(u32_at(&bmp, 34) as usize, 3 * 2 * 4);
        // The pixels follow in BGRA order, and round-trip cleanly through a BMP decoder.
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
        // 1x: CSS pixels are image pixels.
        assert_eq!(
            css_to_image_point(10.0, 20.0, 1.0, (100, 100)),
            Some((10, 20))
        );
        // 2x: a CSS pixel covers two image pixels; its first one is picked.
        assert_eq!(
            css_to_image_point(10.5, 20.0, 2.0, (400, 400)),
            Some((21, 40))
        );
        // The far edge still lands on the last pixel.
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
        // An overlay opened for one mode keeps it, whatever is sent.
        assert_eq!(
            resolve(false, Intent::Colour, CaptureMode::Region, Some(choice)),
            Resolved {
                intent: Intent::Colour,
                mode: CaptureMode::Region,
                delay: None,
            }
        );
        // Nothing chosen: the overlay's own intent and mode.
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
        // Longer than the toolbar offers is cut to its longest.
        assert_eq!(
            delay(timed(Intent::Capture, 600)),
            Some(Duration::from_secs(10))
        );
        assert_eq!(delay(timed(Intent::Text, 5)), None);
        assert_eq!(delay(timed(Intent::Colour, 5)), None);
        assert_eq!(delay(timed(Intent::Record, 5)), None);
        // Not from an overlay without the toolbar.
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
        // A page that sends no choice of its own finishes with the shared one.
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
        // A region that no longer fits the frozen image is not offered.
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
        // Taken on DP-1 while it was index 0.
        let last = LastRegion {
            monitor: screen(0, "DP-1", 0),
            rect,
        };
        // After a replug DP-2 is index 0 and DP-1 index 1.
        let dp2 = screen(0, "DP-2", 0);
        let dp1 = screen(1, "DP-1", 1920);
        let monitors = [dp2.clone(), dp1.clone()];
        assert_eq!(
            last_region_on(Some(&last), &dp1, &monitors, (1920, 1080)),
            Some(rect)
        );
        // DP-2 only matches by index, and DP-1 matched by name first.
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
        // Found by name even after the monitors were reordered.
        let reordered = [monitor(0, "DP-2", 1920), monitor(1, "HDMI-1", 1920)];
        assert_eq!(find_monitor(&wanted, &reordered).map(|m| m.index), Some(0));
        // A renamed output falls back to the same position.
        let renamed = [monitor(0, "eDP-1", 2560), monitor(1, "DP-3", 1920)];
        assert_eq!(find_monitor(&wanted, &renamed).map(|m| m.index), Some(1));
        // A different resolution is a different place: not found.
        let resized = [monitor(0, "eDP-1", 2560), monitor(1, "DP-2", 2560)];
        assert_eq!(find_monitor(&wanted, &resized), None);
        assert_eq!(find_monitor(&wanted, &[]), None);
    }

    #[test]
    fn overlays_are_placed_in_each_display_s_own_points() {
        // The #207 layout: the main display at 2x, a 1x display above it
        // and a 2x display to its right, each frame in pixels at its scale.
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
        // Repeated calls for the same overlay are idempotent.
        assert_eq!(session.mark_opaque("overlay-1"), Ok(false));
        // A second display transitions on its own once its image is painted.
        assert_eq!(session.mark_opaque("overlay-2"), Ok(true));
        assert!(session.frames["overlay-2"].opaque);
        // A prewarmed spare or unrelated window cannot be marked opaque.
        assert_eq!(
            session.mark_opaque("overlay-spare"),
            Err("this window is not a capture overlay")
        );
        drop(guard);

        // A new session starts transparent again even with reused labels.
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
}
