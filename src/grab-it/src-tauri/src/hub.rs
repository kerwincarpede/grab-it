use std::{
    collections::HashSet,
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::{Emitter, Manager, Rect, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::rt::{AppHandle, WebviewWindow};
use crate::windows::E2eBrowserArgs;
use crate::{
    actions::{self, Action},
    screen, tray, update,
    windows::{self, MainView},
};

pub const LABEL: &str = "hub";
pub const HUB_SHOWN_EVENT: &str = "hub-shown";
pub const HUB_ACTIVITY_EVENT: &str = "hub-activity";

const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 540.0;
const GAP: f64 = 6.0;
const HIDE_SETTLE: Duration = Duration::from_millis(180);
const REOPEN_GUARD: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct HubState {
    hidden_at: Mutex<Option<Instant>>,
}

pub fn toggle(app: &AppHandle, anchor: Option<Rect>) {
    let just_hidden = app
        .state::<HubState>()
        .hidden_at
        .lock()
        .map(|at| at.is_some_and(|at| at.elapsed() < REOPEN_GUARD))
        .unwrap_or(false);
    if let Some(window) = app.get_webview_window(LABEL) {
        if window.is_visible().unwrap_or(false) || just_hidden {
            let _ = window.hide();
            return;
        }
        let zoom = zoom(app);
        place(app, &window, anchor, zoom);
        let _ = window.emit(HUB_SHOWN_EVENT, ());
        let _ = window.show();
        let _ = focus(&window);
        return;
    }
    if let Err(err) = create(app, anchor) {
        eprintln!("Grab-it: could not open the menu bar hub: {err}");
    }
}

fn zoom(app: &AppHandle) -> f64 {
    app.try_state::<crate::commands::SettingsState>()
        .map(|state| crate::commands::lock(&state).get().appearance.hub_zoom())
        .unwrap_or_else(|| crate::settings::Appearance::default().hub_zoom())
}

fn apply_zoom(window: &WebviewWindow, zoom: f64) -> tauri::Result<()> {
    window.set_size(tauri::LogicalSize::new(WIDTH * zoom, HEIGHT * zoom))?;
    window.set_zoom(zoom)?;
    #[cfg(target_os = "macos")]
    windows::round_corners(window, CORNER_RADIUS * zoom)?;
    Ok(())
}

pub fn resize(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL)
        && let Err(err) = apply_zoom(&window, zoom(app))
    {
        eprintln!("Grab-it: could not resize the menu bar hub: {err}");
    }
}

fn create(app: &AppHandle, anchor: Option<Rect>) -> tauri::Result<()> {
    let zoom = zoom(app);
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html#/hub".into()))
        .e2e_browser_args()
        .title("Grab-it")
        .inner_size(WIDTH * zoom, HEIGHT * zoom)
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .shadow(true)
        .visible(false);
    #[cfg(target_os = "macos")]
    let builder = builder.focused(false);
    let window = builder.build()?;
    #[cfg(target_os = "macos")]
    crate::panel::make_panel(&window)?;
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Focused(false) = event {
            hide(&handle);
            if let Ok(mut at) = handle.state::<HubState>().hidden_at.lock() {
                *at = Some(Instant::now());
            }
        }
    });
    apply_zoom(&window, zoom)?;
    place(app, &window, anchor, zoom);
    window.show()?;
    focus(&window)
}

fn focus(window: &WebviewWindow) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    return crate::panel::focus(window);
    #[cfg(not(target_os = "macos"))]
    window.set_focus()
}

#[cfg(target_os = "macos")]
const CORNER_RADIUS: f64 = 12.0;

pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

fn place(app: &AppHandle, window: &WebviewWindow, anchor: Option<Rect>, zoom: f64) {
    let Some(anchor) = anchor else {
        let _ = window.center();
        return;
    };
    let position = anchor.position.to_physical::<f64>(1.0);
    let size = anchor.size.to_physical::<f64>(1.0);
    let icon = Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    };
    if !place_under(app, window, icon, zoom) {
        let _ = window.center();
    }
}

#[cfg(target_os = "macos")]
fn place_under(app: &AppHandle, window: &WebviewWindow, icon: Bounds, zoom: f64) -> bool {
    let monitors = app.available_monitors().unwrap_or_default();
    let displays: Vec<Display> = monitors.iter().map(display_of).collect();
    let main_scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map_or(1.0, |main| main.scale_factor());
    let pointer = app
        .cursor_position()
        .ok()
        .map(|at| (at.x / main_scale, at.y / main_scale));
    let monitor = match icon_display(icon, &displays, pointer) {
        Some(index) => monitors[index].clone(),
        None => match app.primary_monitor().ok().flatten() {
            Some(monitor) => monitor,
            None => return false,
        },
    };
    let display = display_of(&monitor);
    let scale = display.scale;
    let area = monitor.work_area();
    let area = Bounds {
        x: f64::from(area.position.x) / scale,
        y: f64::from(area.position.y) / scale,
        width: f64::from(area.size.width) / scale,
        height: f64::from(area.size.height) / scale,
    };
    let icon = Bounds {
        x: icon.x / scale,
        y: icon.y / scale,
        width: icon.width / scale,
        height: icon.height / scale,
    };
    let size = hub_size((WIDTH * zoom, HEIGHT * zoom), GAP, area);
    let _ = window.set_size(tauri::LogicalSize::new(size.0, size.1));
    let (x, y) = hub_position(
        icon,
        size,
        GAP,
        area,
        display.bounds.y + display.bounds.height / 2.0,
    );
    let _ = window.set_position(tauri::LogicalPosition::new(x.round(), y.round()));
    true
}

#[cfg(not(target_os = "macos"))]
fn place_under(app: &AppHandle, window: &WebviewWindow, icon: Bounds, zoom: f64) -> bool {
    let Some(monitor) = app
        .monitor_from_point(icon.x, icon.y)
        .ok()
        .flatten()
        .or_else(|| app.primary_monitor().ok().flatten())
    else {
        return false;
    };
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let screen = monitor.size();
    let origin = monitor.position();
    let area = Bounds {
        x: f64::from(area.position.x),
        y: f64::from(area.position.y),
        width: f64::from(area.size.width),
        height: f64::from(area.size.height),
    };
    let gap = GAP * scale;
    let size = hub_size((WIDTH * zoom * scale, HEIGHT * zoom * scale), gap, area);
    let _ = window.set_size(tauri::PhysicalSize::new(
        size.0.round() as u32,
        size.1.round() as u32,
    ));
    let (x, y) = hub_position(
        icon,
        size,
        gap,
        area,
        f64::from(origin.y) + f64::from(screen.height) / 2.0,
    );
    let _ = window.set_position(tauri::PhysicalPosition::new(
        x.round() as i32,
        y.round() as i32,
    ));
    true
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Display {
    bounds: Bounds,
    scale: f64,
}

#[cfg(target_os = "macos")]
fn display_of(monitor: &tauri::Monitor) -> Display {
    let scale = monitor.scale_factor();
    let position = monitor.position();
    let size = monitor.size();
    Display {
        bounds: Bounds {
            x: f64::from(position.x) / scale,
            y: f64::from(position.y) / scale,
            width: f64::from(size.width) / scale,
            height: f64::from(size.height) / scale,
        },
        scale,
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn icon_display(icon: Bounds, displays: &[Display], pointer: Option<(f64, f64)>) -> Option<usize> {
    let centre = icon.x + icon.width / 2.0;
    displays
        .iter()
        .enumerate()
        .filter(|(_, display)| {
            let x = centre / display.scale;
            x >= display.bounds.x && x < display.bounds.x + display.bounds.width
        })
        .map(|(index, display)| {
            let clicked = pointer.is_some_and(|at| display.bounds.contains(at));
            let off = (icon.y / display.scale - display.bounds.y).abs();
            (index, !clicked, off)
        })
        .min_by(|a, b| a.1.cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|(index, ..)| index)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Bounds {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Bounds {
    fn contains(&self, (x, y): (f64, f64)) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

fn hub_size((width, height): (f64, f64), gap: f64, area: Bounds) -> (f64, f64) {
    let room = area.height - gap * 2.0;
    (width, if room > 0.0 { height.min(room) } else { height })
}

fn hub_position(
    icon: Bounds,
    (width, height): (f64, f64),
    gap: f64,
    area: Bounds,
    screen_middle: f64,
) -> (f64, f64) {
    let centred = icon.x + icon.width / 2.0 - width / 2.0;
    let max_x = (area.x + area.width - width - gap).max(area.x);
    let x = centred.clamp((area.x + gap).min(max_x), max_x);
    let below = icon.y + icon.height / 2.0 < screen_middle;
    let y = if below {
        (icon.y + icon.height + gap).max(area.y + gap)
    } else {
        (icon.y - height - gap)
            .min(area.y + area.height - height - gap)
            .max(area.y)
    };
    (x, y)
}

#[tauri::command]
#[specta::specta]
pub fn hub_capture(
    kind: String,
    delay_seconds: Option<u64>,
    monitor: Option<usize>,
    app: AppHandle,
    window: WebviewWindow,
) -> Result<(), String> {
    if kind == "steps" {
        hide(&app);
        std::thread::spawn(move || {
            std::thread::sleep(HIDE_SETTLE);
            crate::steps::toggle(&app, crate::steps::Trigger::Click);
        });
        return Ok(());
    }
    let action = match kind.as_str() {
        "allInOne" => Action::AllInOne,
        "scroll" => Action::Scroll,
        "region" => Action::Region,
        "window" => Action::Window,
        "screen" => Action::Screen,
        "monitor" => Action::Monitor(monitor.ok_or("which monitor?")?),
        "repeat" => Action::Repeat,
        "record" => Action::Record,
        "text" => Action::Text,
        "colour" => Action::Colour,
        other => return Err(format!("unknown capture: {other}")),
    };
    hide(&app);
    let library_hidden = window.label() == windows::MAIN_LABEL
        && hides_library(action, crate::record::session(&app).is_some())
        && window.is_visible().unwrap_or(false)
        && window.hide().is_ok();
    let delay = match delay_seconds.unwrap_or(0).min(60) {
        0 => HIDE_SETTLE,
        seconds => Duration::from_secs(seconds),
    };
    if library_hidden {
        crate::timer_bar::after(&app, delay, move |app| {
            let editors = editor_labels(app);
            actions::start(app, action);
            show_library_when_done(app, editors);
        });
    } else {
        actions::start_after(&app, action, delay);
    }
    Ok(())
}

const LIBRARY_POLL: Duration = Duration::from_millis(200);
const LIBRARY_QUIET: Duration = Duration::from_secs(1);

fn hides_library(action: Action, recording: bool) -> bool {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return false;
    }
    !(recording && matches!(action, Action::Record | Action::AllInOne))
}

fn capture_under_way(app: &AppHandle) -> bool {
    crate::overlay::is_open(app)
        || crate::record::session(app).is_some()
        || crate::scroll::active(app)
        || app.get_webview_window(crate::timer_bar::LABEL).is_some()
}

fn is_editor(label: &str) -> bool {
    label.starts_with(windows::EDITOR_LABEL_PREFIX)
        || label.starts_with(windows::RECORDING_LABEL_PREFIX)
}

fn editor_labels(app: &AppHandle) -> HashSet<String> {
    app.webview_windows()
        .into_keys()
        .filter(|label| is_editor(label))
        .collect()
}

fn show_library_when_done(app: &AppHandle, editors: HashSet<String>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut quiet = Duration::ZERO;
        while quiet < LIBRARY_QUIET {
            std::thread::sleep(LIBRARY_POLL);
            quiet = if capture_under_way(&app) {
                Duration::ZERO
            } else {
                quiet + LIBRARY_POLL
            };
        }
        let Some(library) = app.get_webview_window(windows::MAIN_LABEL) else {
            return;
        };
        let opened = app
            .webview_windows()
            .into_iter()
            .find_map(|(label, window)| {
                (is_editor(&label) && !editors.contains(&label)).then_some(window)
            });
        let shown = windows::bring_to_front(&library)
            .and_then(|()| opened.map_or(Ok(()), |window| windows::bring_to_front(&window)));
        if let Err(err) = shown {
            eprintln!("Grab-it: could not show the Library again: {err}");
        }
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
pub struct HubActivity {
    recording: bool,
    steps: bool,
}

fn activity(app: &AppHandle) -> HubActivity {
    HubActivity {
        recording: crate::record::session(app).is_some(),
        steps: crate::steps::is_running(),
    }
}

pub fn activity_changed(app: &AppHandle) {
    let activity = activity(app);
    for label in [LABEL, windows::MAIN_LABEL] {
        if app.get_webview_window(label).is_some() {
            let _ = app.emit_to(label, HUB_ACTIVITY_EVENT, activity);
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn hub_activity(app: AppHandle) -> HubActivity {
    activity(&app)
}

#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct HubMonitor {
    index: usize,
    label: String,
}

#[tauri::command]
#[specta::specta]
pub fn hub_monitors() -> Vec<HubMonitor> {
    screen::monitors()
        .unwrap_or_default()
        .iter()
        .map(|monitor| HubMonitor {
            index: monitor.index,
            label: tray::monitor_label(monitor),
        })
        .collect()
}

#[tauri::command]
#[specta::specta]
pub fn hub_open(view: String, app: AppHandle) -> Result<(), String> {
    let view = match view.as_str() {
        "library" => MainView::Library,
        "settings" => MainView::Settings,
        "ai-settings" => MainView::AiSettings,
        "welcome" => MainView::Welcome,
        "updates" => MainView::Updates,
        other => return Err(format!("unknown view: {other}")),
    };
    std::thread::spawn(move || {
        if let Err(err) = windows::show_main(&app, view) {
            eprintln!("Grab-it: {err}");
        }
        hide(&app);
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn hub_check_updates(app: AppHandle) {
    hide(&app);
    update::user_check(&app);
}

#[tauri::command]
#[specta::specta]
pub fn hub_quit(app: AppHandle) {
    hide(&app);
    tray::quit(&app);
}

#[tauri::command]
#[specta::specta]
pub fn hub_hide(app: AppHandle) {
    hide(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Bounds = Bounds {
        x: 0.0,
        y: 50.0,
        width: 3000.0,
        height: 1900.0,
    };

    fn icon(x: f64, y: f64) -> Bounds {
        Bounds {
            x,
            y,
            width: 50.0,
            height: 50.0,
        }
    }

    #[test]
    fn every_capture_hides_the_library() {
        #[cfg(target_os = "linux")]
        if crate::portal::is_wayland() {
            return;
        }
        for action in [
            Action::Region,
            Action::AllInOne,
            Action::Window,
            Action::Screen,
            Action::Monitor(0),
            Action::Repeat,
            Action::Record,
            Action::Scroll,
            Action::Text,
            Action::Colour,
        ] {
            assert!(hides_library(action, false), "{action:?}");
        }
        assert!(hides_library(Action::Region, true));
    }

    #[test]
    fn only_editors_stay_in_front_of_the_library() {
        assert!(is_editor("editor-3"));
        assert!(is_editor("recording-1"));
        for label in [
            "main",
            "hub",
            "quick",
            "overlay-0",
            "timer-bar",
            "record-bar",
        ] {
            assert!(!is_editor(label), "{label}");
        }
    }

    #[test]
    fn stopping_a_recording_leaves_the_library_open() {
        assert!(!hides_library(Action::Record, true));
        assert!(!hides_library(Action::AllInOne, true));
    }

    #[test]
    fn hub_hangs_under_a_menu_bar_icon() {
        let (x, y) = hub_position(icon(2000.0, 0.0), (720.0, 984.0), 12.0, AREA, 1000.0);
        assert_eq!(x, 2025.0 - 360.0);
        assert_eq!(y, 62.0);
    }

    #[test]
    fn hub_stays_on_screen_near_the_right_edge() {
        let (x, _) = hub_position(icon(2950.0, 0.0), (720.0, 984.0), 12.0, AREA, 1000.0);
        assert_eq!(x, 3000.0 - 720.0 - 12.0);
    }

    #[test]
    fn hub_sits_above_a_taskbar_icon() {
        let area = Bounds {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1040.0,
        };
        let (_, y) = hub_position(icon(1700.0, 1046.0), (360.0, 492.0), 6.0, area, 540.0);
        assert_eq!(y, 1040.0 - 492.0 - 6.0);
    }

    #[test]
    fn hub_fits_a_small_or_highly_scaled_display() {
        let area = Bounds {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 996.0,
        };
        let (scale, zoom) = (1.75, 1.2);
        let gap = GAP * scale;
        let size = hub_size((WIDTH * zoom * scale, HEIGHT * zoom * scale), gap, area);
        assert!(HEIGHT * zoom * scale > area.height);
        let (_, y) = hub_position(icon(1700.0, 1010.0), size, gap, area, 540.0);
        assert!(y >= 0.0, "the top is at {y}");
        assert!(y + size.1 <= area.height);

        let roomy = Bounds {
            height: 2000.0,
            ..area
        };
        assert_eq!(hub_size((320.0, 540.0), GAP, roomy), (320.0, 540.0));
    }

    #[test]
    fn hub_opens_on_a_display_hardly_wider_than_itself() {
        for width in [300.0, 320.0, 325.0, 330.0, 342.0] {
            let area = Bounds {
                x: 1000.0,
                y: 0.0,
                width,
                height: 192.0,
            };
            let (x, _) = hub_position(icon(1250.0, 200.0), (WIDTH, 180.0), GAP, area, 96.0);
            assert!(x >= area.x, "{width}: {x}");
            assert!(x == area.x || x + WIDTH <= area.x + width, "{width}: {x}");
        }
    }

    fn displays_206() -> Vec<Display> {
        let display = |x, y, width, height, scale| Display {
            bounds: Bounds {
                x,
                y,
                width,
                height,
            },
            scale,
        };
        vec![
            display(0.0, 0.0, 3008.0, 1692.0, 2.0),
            display(3008.0, 0.0, 3008.0, 1692.0, 2.0),
            display(1640.0, -1080.0, 2560.0, 1080.0, 1.0),
        ]
    }

    fn icon_206(y: f64) -> Bounds {
        Bounds {
            x: 4080.0,
            y,
            width: 70.0,
            height: 54.0,
        }
    }

    #[test]
    fn the_icon_is_on_the_main_display_with_the_menu_bar_shown() {
        assert_eq!(icon_display(icon_206(0.0), &displays_206(), None), Some(0));
    }

    #[test]
    fn the_icon_is_on_the_main_display_with_the_menu_bar_hidden() {
        assert_eq!(
            icon_display(icon_206(-54.0), &displays_206(), None),
            Some(0)
        );
    }

    #[test]
    fn the_icon_is_on_the_display_that_was_clicked() {
        let display = |x, width, height, scale| Display {
            bounds: Bounds {
                x,
                y: 0.0,
                width,
                height,
            },
            scale,
        };
        let displays = [
            display(0.0, 1512.0, 982.0, 2.0),
            display(1512.0, 1920.0, 1080.0, 1.0),
        ];
        let on_the_monitor = Bounds {
            x: 2500.0,
            y: 0.0,
            width: 35.0,
            height: 24.0,
        };
        let clicked = Some((2510.0, 12.0));
        assert_eq!(icon_display(on_the_monitor, &displays, clicked), Some(1));
        let on_the_macbook = Bounds {
            x: 2000.0,
            width: 70.0,
            height: 74.0,
            ..on_the_monitor
        };
        let clicked = Some((1010.0, 12.0));
        assert_eq!(icon_display(on_the_macbook, &displays, clicked), Some(0));
    }

    #[test]
    fn no_display_holds_an_icon_off_every_display() {
        let icon = Bounds {
            x: 20000.0,
            ..icon_206(0.0)
        };
        assert_eq!(icon_display(icon, &displays_206(), None), None);
        assert_eq!(icon_display(icon_206(0.0), &[], None), None);
    }

    #[test]
    fn hub_centres_under_the_icon_in_points() {
        let displays = displays_206();
        let display = displays[icon_display(icon_206(-54.0), &displays, None).unwrap()];
        let scale = display.scale;
        let icon = icon_206(-54.0);
        let icon = Bounds {
            x: icon.x / scale,
            y: icon.y / scale,
            width: icon.width / scale,
            height: icon.height / scale,
        };
        let (x, y) = hub_position(
            icon,
            (WIDTH, HEIGHT),
            GAP,
            display.bounds,
            display.bounds.y + display.bounds.height / 2.0,
        );
        assert_eq!(x, 2040.0 + 35.0 / 2.0 - WIDTH / 2.0);
        assert_eq!(y, GAP);
        assert!(x >= 0.0 && x + WIDTH <= 3008.0);
    }
}
