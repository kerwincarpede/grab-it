use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tauri::{
    LogicalPosition, LogicalSize, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent,
    ipc::InvokeBody,
};

use crate::library::LibraryState;
use crate::rt::{AppHandle, WebviewWindow};
use crate::windows::E2eBrowserArgs;
use crate::{file_clipboard, tray, windows};

pub const LABEL_PREFIX: &str = "pin-";
const PINS_DIR: &str = "pins";

const MAX_SCREEN_SHARE: f64 = 0.6;
const MIN_SIDE: f64 = 64.0;
const MAX_ZOOM: f64 = 4.0;
const GONE: &str = "This capture is no longer in the Library.";
const MIN_WINDOW: (f64, f64) = (240.0, 96.0);
const ZOOM_PAUSE: Duration = Duration::from_millis(400);

struct Pin {
    path: PathBuf,
    shot: Option<i64>,
    png: Option<Arc<[u8]>>,
    temporary: bool,
    size: (u32, u32),
    shown: (f64, f64),
    zooming: Option<Zooming>,
    locked: bool,
}

#[derive(Debug, Clone, Copy)]
struct Zooming {
    at: Instant,
    origin: (f64, f64),
    around: (f64, f64),
}

#[derive(Default)]
pub struct PinState(Mutex<HashMap<String, Pin>>);

impl PinState {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Pin>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn set_locked(&self, label: &str, locked: bool) -> bool {
        match self.lock().get_mut(label) {
            Some(pin) => {
                pin.locked = locked;
                true
            }
            None => false,
        }
    }

    fn locked_labels(&self) -> Vec<String> {
        let mut labels: Vec<String> = self
            .lock()
            .iter()
            .filter(|(_, pin)| pin.locked)
            .map(|(label, _)| label.clone())
            .collect();
        labels.sort();
        labels
    }

    fn any_locked(&self) -> bool {
        self.lock().values().any(|pin| pin.locked)
    }
}

pub fn nudged_position(current: (f64, f64), delta: (f64, f64)) -> (f64, f64) {
    ((current.0 + delta.0).round(), (current.1 + delta.1).round())
}

pub fn initial_size(image: (u32, u32), monitor: (f64, f64), scale: f64) -> (f64, f64) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let width = f64::from(image.0.max(1)) / scale;
    let height = f64::from(image.1.max(1)) / scale;
    let fit = (monitor.0 * MAX_SCREEN_SHARE / width)
        .min(monitor.1 * MAX_SCREEN_SHARE / height)
        .min(1.0);
    let fit = if fit.is_finite() && fit > 0.0 {
        fit
    } else {
        1.0
    };
    (
        (width * fit).round().max(1.0),
        (height * fit).round().max(1.0),
    )
}

pub fn zoomed_size(current_width: f64, image: (u32, u32), factor: f64) -> (f64, f64) {
    let image_width = f64::from(image.0.max(1));
    let image_height = f64::from(image.1.max(1));
    let ratio = image_height / image_width;
    let min_width = if ratio >= 1.0 {
        MIN_SIDE / ratio
    } else {
        MIN_SIDE
    }
    .min(image_width * MAX_ZOOM);
    let wanted = if factor < 1.0 {
        (current_width * factor).min(current_width - 1.0)
    } else {
        (current_width * factor).max(current_width + 1.0)
    };
    let width = wanted.clamp(min_width, image_width * MAX_ZOOM);
    let width = if factor < 1.0 {
        width.min(current_width)
    } else {
        width.max(current_width)
    };
    (width.round().max(1.0), (width * ratio).round().max(1.0))
}

fn zoomed_origin(
    origin: (f64, f64),
    around: (f64, f64),
    before: (f64, f64),
    after: (f64, f64),
) -> (f64, f64) {
    let along = |origin: f64, around: f64, before: (f64, f64), after: (f64, f64)| {
        let ((shown, window), (next, next_window)) = (before, after);
        let inside = (around - origin - (window - shown) / 2.0).clamp(0.0, shown);
        let kept = (next_window - next) / 2.0 + inside / shown.max(1.0) * next;
        let edge = (window - shown) / 2.0 + inside;
        (origin + edge - kept).round()
    };
    let (window, next_window) = (window_size(before), window_size(after));
    (
        along(
            origin.0,
            around.0,
            (before.0, window.0),
            (after.0, next_window.0),
        ),
        along(
            origin.1,
            around.1,
            (before.1, window.1),
            (after.1, next_window.1),
        ),
    )
}

fn window_size(shown: (f64, f64)) -> (f64, f64) {
    (shown.0.max(MIN_WINDOW.0), shown.1.max(MIN_WINDOW.1))
}

fn largest_window(image: (u32, u32)) -> (f64, f64) {
    window_size((
        f64::from(image.0.max(1)) * MAX_ZOOM,
        f64::from(image.1.max(1)) * MAX_ZOOM,
    ))
}

fn shown_width(window: (f64, f64), last: (f64, f64), image: (u32, u32)) -> f64 {
    let expected = window_size(last);
    if (window.0 - expected.0).abs() <= 1.0 && (window.1 - expected.1).abs() <= 1.0 {
        return last.0;
    }
    let ratio = f64::from(image.0.max(1)) / f64::from(image.1.max(1));
    window.0.min(window.1 * ratio)
}

pub(crate) fn register(
    app: &AppHandle,
    label: &str,
    path: &Path,
    temporary: bool,
    size: (u32, u32),
    shown: (f64, f64),
) {
    let shot = app
        .state::<LibraryState>()
        .lock()
        .id_for_path(path)
        .unwrap_or_default();
    app.state::<PinState>().lock().insert(
        label.to_owned(),
        Pin {
            path: path.to_path_buf(),
            shot,
            png: None,
            temporary,
            size,
            shown,
            zooming: None,
            locked: false,
        },
    );
}

pub fn open(app: &AppHandle, path: &Path, temporary: bool) -> Result<(), String> {
    static NEXT_PIN: AtomicU32 = AtomicU32::new(1);

    let size = crate::picture::dimensions(path)
        .map_err(|err| format!("could not open {}: {err}", path.display()))?;
    let monitor = app.primary_monitor().ok().flatten();
    let (monitor_size, scale) = match &monitor {
        Some(monitor) => {
            let scale = monitor.scale_factor();
            let size = monitor.size();
            (
                (
                    f64::from(size.width) / scale,
                    f64::from(size.height) / scale,
                ),
                scale,
            )
        }
        None => ((1280.0, 720.0), 1.0),
    };
    let shown = initial_size(size, monitor_size, scale);
    let (width, height) = window_size(shown);
    let (max_width, max_height) = largest_window(size);

    let label = format!("{LABEL_PREFIX}{}", NEXT_PIN.fetch_add(1, Ordering::Relaxed));
    register(app, &label, path, temporary, size, shown);
    let built = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html#/pin".into()))
        .e2e_browser_args()
        .title("Grab-it pin")
        .inner_size(width, height)
        .min_inner_size(MIN_WINDOW.0, MIN_WINDOW.1)
        .max_inner_size(max_width, max_height)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .center()
        .build();
    let window = match built {
        Ok(window) => window,
        Err(err) => {
            forget(app, &label);
            return Err(format!("could not pin the capture: {err}"));
        }
    };
    let handle = app.clone();
    window.on_window_event(move |event| {
        if matches!(event, WindowEvent::Destroyed) {
            forget(&handle, &label);
        }
    });
    Ok(())
}

fn forget(app: &AppHandle, label: &str) {
    let pin = app.state::<PinState>().lock().remove(label);
    let was_locked = pin.as_ref().is_some_and(|pin| pin.locked);
    if let Some(pin) = pin.filter(|pin| pin.temporary) {
        let _ = fs::remove_file(pin.path);
    }
    if was_locked {
        sync_tray(app);
    }
}

fn sync_tray(app: &AppHandle) {
    let any_locked = app.state::<PinState>().any_locked();
    tray::set_unlock_enabled(app, any_locked);
}

pub fn unlock_all(app: &AppHandle) {
    let state = app.state::<PinState>();
    for label in state.locked_labels() {
        let Some(window) = app.get_webview_window(&label) else {
            continue;
        };
        match window.set_ignore_cursor_events(false) {
            Ok(()) => {
                state.set_locked(&label, false);
            }
            Err(err) => eprintln!("Grab-it: could not unlock a pin: {err}"),
        }
    }
    sync_tray(app);
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PinInfo {
    pub width: u32,
    pub height: u32,
    pub editable: bool,
    pub warn_covered: bool,
    pub can_fade: bool,
    pub shown: PinSize,
}

#[derive(Debug, Clone, Copy, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PinPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PinSize {
    pub width: u32,
    pub height: u32,
    pub window_width: u32,
    pub window_height: u32,
}

impl PinSize {
    fn of(shown: (f64, f64)) -> Self {
        let window = window_size(shown);
        Self {
            width: shown.0 as u32,
            height: shown.1 as u32,
            window_width: window.0 as u32,
            window_height: window.1 as u32,
        }
    }
}

fn with_pin<T>(
    window: &WebviewWindow,
    state: &PinState,
    read: impl FnOnce(&Pin) -> T,
) -> Result<T, String> {
    state
        .lock()
        .get(window.label())
        .map(read)
        .ok_or_else(|| "this window is not a pin".to_owned())
}

#[tauri::command]
#[specta::specta]
pub fn pin_info(window: WebviewWindow, state: State<'_, PinState>) -> Result<PinInfo, String> {
    static WARNED: AtomicBool = AtomicBool::new(false);

    let warn_covered = windows::desktop_places_windows() && !WARNED.swap(true, Ordering::Relaxed);
    let can_fade = crate::compositor::is_running();
    with_pin(&window, &state, |pin| PinInfo {
        width: pin.size.0,
        height: pin.size.1,
        editable: !pin.temporary,
        warn_covered,
        can_fade,
        shown: PinSize::of(pin.shown),
    })
}

fn pinned_png(window: &WebviewWindow, state: &PinState) -> Result<Arc<[u8]>, String> {
    let (path, kept) = with_pin(window, state, |pin| (pin.path.clone(), pin.png.clone()))?;
    if let Some(png) = kept {
        return Ok(png);
    }
    let fail = |err: &dyn std::fmt::Display| format!("could not open {}: {err}", path.display());
    let bytes = fs::read(&path).map_err(|err| fail(&err))?;
    let png: Arc<[u8]> = crate::picture::for_the_page(bytes)
        .map_err(|err| fail(&err))?
        .into();
    if let Some(pin) = state.lock().get_mut(window.label()) {
        pin.png = Some(png.clone());
    }
    Ok(png)
}

fn capture_path(library: &LibraryState, shot: Option<i64>, path: PathBuf) -> Option<PathBuf> {
    shot.and_then(|id| library.lock().get(id).ok())
        .map(|shot| shot.path)
        .into_iter()
        .chain([path])
        .find(|path| path.is_file())
}

#[tauri::command(async)]
pub fn pin_image(
    window: WebviewWindow,
    state: State<'_, PinState>,
) -> Result<tauri::ipc::Response, String> {
    let png = pinned_png(&window, &state)?;
    Ok(tauri::ipc::Response::new(png.to_vec()))
}

#[tauri::command]
#[specta::specta]
pub fn pin_zoom(
    factor: f64,
    around: PinPoint,
    window: WebviewWindow,
    state: State<'_, PinState>,
) -> Result<PinSize, String> {
    if !(factor.is_finite() && factor > 0.0 && around.x.is_finite() && around.y.is_finite()) {
        return Err("bad zoom factor".to_owned());
    }
    let (image, last, zooming) =
        with_pin(&window, &state, |pin| (pin.size, pin.shown, pin.zooming))?;
    let zooming = zooming.filter(|zooming| zooming.at.elapsed() < ZOOM_PAUSE);
    let (before, origin, around) = match zooming {
        Some(zooming) => (last, zooming.origin, zooming.around),
        None => {
            let scale = window.scale_factor().map_err(|err| err.to_string())?;
            let current = window
                .inner_size()
                .map_err(|err| err.to_string())?
                .to_logical::<f64>(scale);
            let at = window
                .outer_position()
                .map_err(|err| err.to_string())?
                .to_logical::<f64>(scale);
            let width = shown_width((current.width, current.height), last, image);
            let height = width * f64::from(image.1.max(1)) / f64::from(image.0.max(1));
            let around = (at.x + around.x, at.y + around.y);
            ((width, height), (at.x, at.y), around)
        }
    };
    let shown = zoomed_size(before.0, image, factor);
    let size = PinSize::of(shown);
    let origin = zoomed_origin(origin, around, before, shown);
    window
        .set_size(LogicalSize::new(size.window_width, size.window_height))
        .map_err(|err| err.to_string())?;
    window
        .set_position(LogicalPosition::new(origin.0, origin.1))
        .map_err(|err| err.to_string())?;
    if let Some(pin) = state.lock().get_mut(window.label()) {
        pin.shown = shown;
        pin.zooming = Some(Zooming {
            at: Instant::now(),
            origin,
            around,
        });
    }
    Ok(size)
}

#[tauri::command]
#[specta::specta]
pub fn pin_lock(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, PinState>,
) -> Result<(), String> {
    with_pin(&window, &state, |_| ())?;
    window
        .set_ignore_cursor_events(true)
        .map_err(|err| format!("could not lock the pin: {err}"))?;
    state.set_locked(window.label(), true);
    sync_tray(&app);
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn pin_nudge(
    dx: f64,
    dy: f64,
    window: WebviewWindow,
    state: State<'_, PinState>,
) -> Result<(), String> {
    if !(dx.is_finite() && dy.is_finite()) {
        return Err("bad nudge".to_owned());
    }
    with_pin(&window, &state, |_| ())?;
    let scale = window.scale_factor().map_err(|err| err.to_string())?;
    let current = window
        .outer_position()
        .map_err(|err| err.to_string())?
        .to_logical::<f64>(scale);
    let (x, y) = nudged_position((current.x, current.y), (dx, dy));
    window
        .set_position(LogicalPosition::new(x, y))
        .map_err(|err| err.to_string())
}

#[tauri::command(async)]
#[specta::specta]
pub fn pin_copy(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, PinState>,
) -> Result<(), String> {
    let image = crate::picture::from_bytes(&pinned_png(&window, &state)?)
        .map_err(|err| format!("could not copy the pin: {err}"))?
        .into_rgba8();
    file_clipboard::copy_image(&app, &image)
}

#[tauri::command]
#[specta::specta]
pub async fn pin_edit(window: WebviewWindow, app: AppHandle) -> Result<(), String> {
    let state = app.state::<PinState>();
    let (shot, path, temporary) = with_pin(&window, &state, |pin| {
        (pin.shot, pin.path.clone(), pin.temporary)
    })?;
    if temporary {
        return Err("this pin was made in the editor and has no capture to open".to_owned());
    }
    let path = capture_path(&app.state::<LibraryState>(), shot, path).ok_or(GONE)?;
    windows::show_editor(&app, &path).map_err(|err| err.to_string())
}

#[tauri::command]
#[specta::specta]
pub fn pin_close(window: WebviewWindow) -> Result<(), String> {
    window.destroy().map_err(|err| err.to_string())
}

#[tauri::command]
pub async fn editor_pin(request: tauri::ipc::Request<'_>, app: AppHandle) -> Result<(), String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("expected image bytes".to_owned());
    };
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|err| err.to_string())?
        .join(PINS_DIR);
    fs::create_dir_all(&dir).map_err(|err| format!("could not pin the image: {err}"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or_default();
    let path = dir.join(format!("pin-{stamp}.png"));
    fs::write(&path, bytes).map_err(|err| format!("could not pin the image: {err}"))?;
    open(&app, &path, true).inspect_err(|_| {
        let _ = fs::remove_file(&path);
    })
}

pub fn clear_stale(app: &AppHandle) {
    if let Ok(cache) = app.path().app_cache_dir() {
        let _ = fs::remove_dir_all(cache.join(PINS_DIR));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_open_at_one_image_pixel_per_screen_pixel() {
        assert_eq!(
            initial_size((400, 300), (1920.0, 1080.0), 1.0),
            (400.0, 300.0)
        );
        assert_eq!(
            initial_size((400, 300), (1440.0, 900.0), 2.0),
            (200.0, 150.0)
        );
    }

    #[test]
    fn large_pins_shrink_to_fit_the_monitor() {
        assert_eq!(
            initial_size((1920, 1080), (1920.0, 1080.0), 1.0),
            (1152.0, 648.0)
        );
        let (width, height) = initial_size((500, 4000), (1920.0, 1000.0), 1.0);
        assert_eq!(height, 600.0);
        assert_eq!(width, 75.0);
    }

    #[test]
    fn zooming_keeps_the_ratio_and_stays_in_bounds() {
        assert_eq!(zoomed_size(400.0, (400, 200), 1.5), (600.0, 300.0));
        assert_eq!(zoomed_size(1500.0, (400, 200), 2.0), (1600.0, 800.0));
        assert_eq!(zoomed_size(100.0, (400, 200), 0.1), (64.0, 32.0));
        assert_eq!(zoomed_size(100.0, (200, 400), 0.1), (32.0, 64.0));
    }

    #[test]
    fn smaller_never_makes_a_small_pin_bigger() {
        assert_eq!(zoomed_size(40.0, (40, 40), 1.0 / 1.1), (40.0, 40.0));
        assert_eq!(zoomed_size(40.0, (40, 40), 1.1), (64.0, 64.0));
        assert_eq!(zoomed_size(80.0, (40, 40), 1.0 / 1.1), (73.0, 73.0));
        let sliver = zoomed_size(2.0, (100, 3000), 1.1);
        assert_eq!(sliver, (3.0, 90.0), "a narrow pin still grows");
        let retina = initial_size((40, 4), (1440.0, 900.0), 2.0);
        assert_eq!(zoomed_size(retina.0, (40, 4), 0.5), retina);
    }

    #[test]
    fn the_window_always_has_room_for_the_toolbar() {
        assert_eq!(window_size((240.0, 60.0)), (240.0, MIN_WINDOW.1));
        assert_eq!(window_size((78.0, 600.0)), (MIN_WINDOW.0, 600.0));
        assert_eq!(window_size((400.0, 300.0)), (400.0, 300.0));
        assert_eq!(largest_window((10, 10)), MIN_WINDOW);
        assert_eq!(largest_window((500, 4000)), (2000.0, 16000.0));
    }

    #[test]
    fn a_tall_pin_keeps_growing_past_the_height_of_the_screen() {
        let image = (500, 4000);
        let mut shown = (75.0, 600.0);
        for _ in 0..15 {
            let width = shown_width(window_size(shown), shown, image);
            shown = zoomed_size(width, image, 1.1);
        }
        assert!(shown.0 > MIN_WINDOW.0 && shown.1 > 1800.0, "{shown:?}");
        assert!((shown.1 / shown.0 - 8.0).abs() < 0.1);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_in_place() {
        let (before, after) = ((400.0, 200.0), (600.0, 300.0));
        let zoomed = |around| zoomed_origin((100.0, 100.0), around, before, after);
        assert_eq!(zoomed((100.0, 100.0)), (100.0, 100.0));
        assert_eq!(zoomed((300.0, 200.0)), (0.0, 50.0));
        assert_eq!(zoomed((500.0, 100.0)), (-100.0, 100.0));
        let back = zoomed_origin((0.0, 50.0), (300.0, 200.0), after, before);
        assert_eq!(back, (100.0, 100.0));
        assert_eq!(
            zoomed_origin((7.0, 9.0), (50.0, 50.0), before, before),
            (7.0, 9.0)
        );
    }

    #[test]
    fn zooming_a_small_image_allows_for_the_room_around_it() {
        let origin = zoomed_origin((100.0, 100.0), (220.0, 148.0), (40.0, 40.0), (80.0, 80.0));
        assert_eq!(origin, (100.0, 100.0));
        let beside = zoomed_origin((100.0, 100.0), (110.0, 148.0), (40.0, 40.0), (80.0, 80.0));
        assert_eq!(beside, (120.0, 100.0));
    }

    #[test]
    fn a_window_sized_by_hand_or_held_back_is_zoomed_from_what_it_shows() {
        let image = (400, 200);
        assert_eq!(shown_width((400.0, 200.0), (400.0, 200.0), image), 400.0);
        assert_eq!(shown_width((800.0, 200.0), (400.0, 200.0), image), 400.0);
        assert_eq!(shown_width((800.0, 500.0), (400.0, 200.0), image), 800.0);
        assert_eq!(shown_width(MIN_WINDOW, (40.0, 40.0), (40, 40)), 40.0);
    }

    fn pin() -> Pin {
        Pin {
            path: PathBuf::from("pin.png"),
            shot: None,
            png: None,
            temporary: false,
            size: (400, 300),
            shown: (400.0, 300.0),
            zooming: None,
            locked: false,
        }
    }

    #[test]
    fn locking_tracks_which_pins_are_locked() {
        let state = PinState::default();
        state.lock().insert("pin-1".into(), pin());
        state.lock().insert("pin-2".into(), pin());
        assert!(!state.any_locked());
        assert!(state.locked_labels().is_empty());

        assert!(state.set_locked("pin-2", true));
        assert!(state.set_locked("pin-1", true));
        assert!(state.any_locked());
        assert_eq!(state.locked_labels(), ["pin-1", "pin-2"]);

        assert!(state.set_locked("pin-1", false));
        assert_eq!(state.locked_labels(), ["pin-2"]);

        state.lock().remove("pin-2");
        assert!(!state.any_locked());
        assert!(!state.set_locked("pin-2", true));
        assert!(!state.any_locked());
    }

    #[test]
    fn nudges_move_by_whole_logical_pixels() {
        assert_eq!(nudged_position((100.0, 50.0), (1.0, 0.0)), (101.0, 50.0));
        assert_eq!(nudged_position((100.0, 50.0), (0.0, -10.0)), (100.0, 40.0));
        assert_eq!(nudged_position((100.0, 50.0), (-10.0, 0.0)), (90.0, 50.0));
        assert_eq!(nudged_position((100.4, 49.6), (1.0, 1.0)), (101.0, 51.0));
        assert_eq!(nudged_position((0.0, 0.0), (-1.0, -1.0)), (-1.0, -1.0));
    }
}
