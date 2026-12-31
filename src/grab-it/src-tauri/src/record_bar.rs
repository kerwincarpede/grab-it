use std::{
    collections::{BTreeMap, VecDeque},
    fs,
    path::PathBuf,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{
    Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};

use crate::rt::{AppHandle, WebviewWindow};
use crate::windows::E2eBrowserArgs;
use crate::{capture::Rect, record::BarStatus, screen::MonitorInfo};

pub const LABEL: &str = "record-bar";
pub const RECORD_BAR_EVENT: &str = "record-bar-status";
const MEMORY_FILE: &str = "record-bar.json";
const INITIAL_PILL: (f64, f64) = (412.0, 50.0);
const PILL_RADIUS: i32 = 25;
const EDGE: f64 = 10.0;
const SOLID: tauri::webview::Color = tauri::webview::Color(16, 17, 19, 255);
const GAP: f64 = 12.0;
const OWN_MOVE: Duration = Duration::from_millis(300);
const PLACES_KEPT: usize = 8;
const SAVE_DELAY: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn right(&self) -> i32 {
        self.x + self.width as i32
    }

    fn bottom(&self) -> i32 {
        self.y + self.height as i32
    }

    fn centre(&self) -> (i32, i32) {
        (
            self.x + (self.width / 2) as i32,
            self.y + (self.height / 2) as i32,
        )
    }

    fn contains(&self, (x, y): (i32, i32)) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    fn within(&self, edge: i32) -> Area {
        let shrunk = |length: u32| length.saturating_sub(2 * edge.max(0) as u32);
        Area {
            x: self.x + edge,
            y: self.y + edge,
            width: shrunk(self.width),
            height: shrunk(self.height),
        }
    }

    fn overlaps(&self, other: &Area) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub key: String,
    pub work: Area,
    pub scale: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub corner: Corner,
    pub dx: f64,
    pub dy: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Memory {
    pub last_display: Option<String>,
    pub spots: BTreeMap<String, Spot>,
}

pub fn display_for<'a>(
    memory: &Memory,
    displays: &'a [Display],
    recorded: &str,
) -> Option<&'a Display> {
    let by_key = |key: &str| displays.iter().find(|display| display.key == key);
    memory
        .last_display
        .as_deref()
        .and_then(by_key)
        .or_else(|| by_key(recorded))
        .or_else(|| displays.first())
}

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

pub fn spot_of(bar: Area, display: &Display) -> Spot {
    let scale = valid_scale(display.scale);
    let work = display.work;
    let (cx, cy) = bar.centre();
    let (wx, wy) = work.centre();
    let left = cx < wx;
    let top = cy < wy;
    let dx = if left {
        bar.x - work.x
    } else {
        work.right() - bar.right()
    };
    let dy = if top {
        bar.y - work.y
    } else {
        work.bottom() - bar.bottom()
    };
    let corner = match (top, left) {
        (true, true) => Corner::TopLeft,
        (true, false) => Corner::TopRight,
        (false, true) => Corner::BottomLeft,
        (false, false) => Corner::BottomRight,
    };
    Spot {
        corner,
        dx: f64::from(dx.max(0)) / scale,
        dy: f64::from(dy.max(0)) / scale,
    }
}

fn clamp_into(position: (i32, i32), size: (u32, u32), work: Area) -> (i32, i32) {
    let max_x = (work.right() - size.0 as i32).max(work.x);
    let max_y = (work.bottom() - size.1 as i32).max(work.y);
    (
        position.0.clamp(work.x, max_x),
        position.1.clamp(work.y, max_y),
    )
}

pub fn position_at(spot: Option<Spot>, size: (u32, u32), display: &Display) -> (i32, i32) {
    let scale = valid_scale(display.scale);
    let work = display.work;
    let (width, height) = (size.0 as i32, size.1 as i32);
    let position = match spot {
        None => (
            work.x + (work.width as i32 - width) / 2,
            work.y + (GAP * scale).round() as i32,
        ),
        Some(spot) => {
            let dx = (spot.dx * scale).round() as i32;
            let dy = (spot.dy * scale).round() as i32;
            let x = match spot.corner {
                Corner::TopLeft | Corner::BottomLeft => work.x + dx,
                Corner::TopRight | Corner::BottomRight => work.right() - dx - width,
            };
            let y = match spot.corner {
                Corner::TopLeft | Corner::TopRight => work.y + dy,
                Corner::BottomLeft | Corner::BottomRight => work.bottom() - dy - height,
            };
            (x, y)
        }
    };
    clamp_into(position, size, work)
}

fn resting_at(spot: Option<Spot>, size: (u32, u32), display: &Display, edge: i32) -> (i32, i32) {
    let (x, y) = position_at(spot, size, display);
    if spot.is_some() {
        return (x, y);
    }
    (x, (y - edge).max(display.work.y))
}

pub fn pill_around(centre: (i32, i32), size: (u32, u32)) -> Area {
    Area {
        x: centre.0 - (size.0 / 2) as i32,
        y: centre.1 - (size.1 / 2) as i32,
        width: size.0,
        height: size.1,
    }
}

pub fn centre_in_css(
    position: (i32, i32),
    size: (u32, u32),
    origin: (i32, i32),
    scale: f64,
) -> (f64, f64) {
    let scale = valid_scale(scale);
    let pill = Area {
        x: position.0,
        y: position.1,
        width: size.0,
        height: size.1,
    };
    let (x, y) = pill.centre();
    (
        f64::from(x - origin.0) / scale,
        f64::from(y - origin.1) / scale,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct CssPoint {
    pub x: f64,
    pub y: f64,
}

fn bar_centre_in(
    app: &AppHandle,
    monitor: &MonitorInfo,
    monitors: &[tauri::Monitor],
) -> Option<CssPoint> {
    let found = monitor_for(monitor, monitors)?;
    let display = display_of(found);
    let size = pill_size(app, &display);
    let spot = memory(app).spots.get(&display.key).copied();
    let position = resting_at(spot, size, &display, edge(app, display.scale));
    let origin = (found.position().x, found.position().y);
    let (x, y) = centre_in_css(position, size, origin, found.scale_factor());
    Some(CssPoint { x, y })
}

pub(crate) fn pointer_on_with(
    app: &AppHandle,
    monitor: &MonitorInfo,
    cursor: Option<(f64, f64)>,
    monitors: &[tauri::Monitor],
) -> bool {
    let Some(pointer) = cursor else {
        return monitor.is_primary;
    };
    let Some(found) = monitor_for(monitor, monitors) else {
        return monitor.is_primary;
    };
    let area = Area {
        x: found.position().x,
        y: found.position().y,
        width: found.size().width,
        height: found.size().height,
    };
    holds_pointer(app, pointer, area, found.scale_factor())
}

pub(crate) fn overlay_placement(
    app: &AppHandle,
    monitor: &MonitorInfo,
) -> (bool, Option<CssPoint>) {
    let monitors = app.available_monitors().unwrap_or_default();
    let cursor = app.cursor_position().ok().map(|p| (p.x, p.y));
    let pointer_here = pointer_on_with(app, monitor, cursor, &monitors);
    let bar_centre = bar_centre_in(app, monitor, &monitors);
    (pointer_here, bar_centre)
}

pub fn pointer_on(app: &AppHandle, monitor: &MonitorInfo) -> bool {
    let cursor = app.cursor_position().ok().map(|p| (p.x, p.y));
    let monitors = app.available_monitors().unwrap_or_default();
    pointer_on_with(app, monitor, cursor, &monitors)
}

#[cfg(target_os = "macos")]
fn holds_pointer(app: &AppHandle, pointer: (f64, f64), area: Area, scale: f64) -> bool {
    let main_scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map_or(1.0, |main| main.scale_factor());
    pointer_in_points(pointer, main_scale, area, scale)
}

#[cfg(not(target_os = "macos"))]
fn holds_pointer(_app: &AppHandle, pointer: (f64, f64), area: Area, _scale: f64) -> bool {
    area.contains((pointer.0.floor() as i32, pointer.1.floor() as i32))
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn pointer_in_points(pointer: (f64, f64), main_scale: f64, area: Area, scale: f64) -> bool {
    let main_scale = valid_scale(main_scale);
    let scale = valid_scale(scale);
    let (x, y) = (pointer.0 / main_scale, pointer.1 / main_scale);
    let left = f64::from(area.x) / scale;
    let top = f64::from(area.y) / scale;
    let right = left + f64::from(area.width) / scale;
    let bottom = top + f64::from(area.height) / scale;
    x >= left && x < right && y >= top && y < bottom
}

pub fn clear_of(
    position: (i32, i32),
    size: (u32, u32),
    recorded: Area,
    work: Area,
    scale: f64,
    edge: i32,
) -> (i32, i32) {
    let bar = Area {
        x: position.0,
        y: position.1,
        width: size.0,
        height: size.1,
    };
    if !bar.within(edge).overlaps(&recorded) {
        return position;
    }
    let gap = (GAP * valid_scale(scale)).round() as i32 - edge;
    let (width, height) = (size.0 as i32, size.1 as i32);
    let candidates = [
        (position.0, recorded.bottom() + gap),
        (position.0, recorded.y - gap - height),
        (recorded.right() + gap, position.1),
        (recorded.x - gap - width, position.1),
    ];
    candidates
        .into_iter()
        .map(|(x, y)| {
            let along = clamp_into((x, y), size, work);
            if y == position.1 {
                (x, along.1)
            } else {
                (along.0, y)
            }
        })
        .filter(|&(x, y)| {
            let moved = Area {
                x,
                y,
                width: size.0,
                height: size.1,
            };
            x >= work.x
                && y >= work.y
                && moved.right() <= work.right()
                && moved.bottom() <= work.bottom()
                && !moved.within(edge).overlaps(&recorded)
        })
        .min_by_key(|&(x, y)| {
            let beside = y == position.1;
            (beside, (x - position.0).abs() + (y - position.1).abs())
        })
        .unwrap_or(position)
}

#[derive(Debug, Clone, PartialEq)]
struct Home {
    display: Display,
    spot: Option<Spot>,
    recorded: Option<Area>,
    edge: i32,
}

impl Home {
    fn place(&self, size: (u32, u32)) -> (i32, i32) {
        let position = resting_at(self.spot, size, &self.display, self.edge);
        match self.recorded {
            Some(recorded) => clear_of(
                position,
                size,
                recorded,
                self.display.work,
                self.display.scale,
                self.edge,
            ),
            None => position,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Side {
    up: bool,
    free: bool,
}

fn side_for(pill: Area, extra: u32, recorded: Option<Area>, work: Area, edge: i32) -> Side {
    let beside = |up: bool, pill: Area| Area {
        y: if up {
            pill.y - extra as i32
        } else {
            pill.bottom()
        },
        height: extra,
        ..pill
    };
    let free = |up: bool| {
        let window = beside(up, pill);
        window.y >= work.y
            && window.bottom() <= work.bottom()
            && recorded.is_none_or(|recorded| !beside(up, pill.within(edge)).overlaps(&recorded))
    };
    let prefers_up = pill.centre().1 > work.centre().1;
    let up = prefers_up != (free(!prefers_up) && !free(prefers_up));
    Side { up, free: free(up) }
}

#[derive(Debug, Default)]
struct Layout {
    pill: Option<(u32, u32)>,
    menu: Option<u32>,
    up: bool,
    placed_at: Option<Instant>,
    placed: VecDeque<(i32, i32)>,
    home: Option<Home>,
    dragged: bool,
    see_through: Option<bool>,
}

impl Layout {
    fn note_place(&mut self, position: (i32, i32), now: Instant) {
        self.placed_at = Some(now);
        self.placed.push_back(position);
        if self.placed.len() > PLACES_KEPT {
            self.placed.pop_front();
        }
    }

    fn placed_itself(&self, (x, y): (i32, i32), now: Instant) -> bool {
        self.placed_at
            .is_some_and(|at| now.saturating_duration_since(at) < OWN_MOVE)
            || self
                .placed
                .iter()
                .any(|&(left, top)| (left - x).abs() <= 1 && (top - y).abs() <= 1)
    }
}

#[derive(Default)]
pub struct RecordBarState {
    memory: Mutex<Option<Memory>>,
    layout: Mutex<Layout>,
    saves: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn memory_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(MEMORY_FILE))
}

fn memory(app: &AppHandle) -> Memory {
    let state = app.state::<RecordBarState>();
    let mut memory = lock(&state.memory);
    memory
        .get_or_insert_with(|| {
            memory_path(app)
                .and_then(|path| fs::read(path).ok())
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or_default()
        })
        .clone()
}

fn remember(app: &AppHandle, change: impl FnOnce(&mut Memory)) {
    let mut current = memory(app);
    change(&mut current);
    *lock(&app.state::<RecordBarState>().memory) = Some(current.clone());
    let Some(path) = memory_path(app) else {
        return;
    };
    let written = serde_json::to_vec_pretty(&current)
        .map_err(|err| err.to_string())
        .and_then(|json| {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir).map_err(|err| err.to_string())?;
            }
            fs::write(&path, json).map_err(|err| err.to_string())
        });
    if let Err(err) = written {
        eprintln!("Grab-it: could not save where the recording toolbar is: {err}");
    }
}

fn key_of(monitor: &Monitor) -> String {
    monitor.name().cloned().unwrap_or_else(|| {
        let size = monitor.size();
        format!("{}x{}", size.width, size.height)
    })
}

pub(crate) fn display_of(monitor: &Monitor) -> Display {
    let work = monitor.work_area();
    Display {
        key: key_of(monitor),
        work: Area {
            x: work.position.x,
            y: work.position.y,
            width: work.size.width,
            height: work.size.height,
        },
        scale: monitor.scale_factor(),
    }
}

fn displays(app: &AppHandle) -> Vec<Display> {
    app.available_monitors()
        .unwrap_or_default()
        .iter()
        .map(display_of)
        .collect()
}

pub(crate) fn monitor_for<'a>(
    monitor: &MonitorInfo,
    monitors: &'a [Monitor],
) -> Option<&'a Monitor> {
    monitors
        .iter()
        .find(|m| m.name().is_some_and(|name| *name == monitor.name))
        .or_else(|| {
            monitors.iter().find(|m| {
                let pos = m.position();
                let scale = valid_scale(m.scale_factor());
                (pos.x == monitor.x && pos.y == monitor.y)
                    || ((f64::from(pos.x) / scale).round() as i32 == monitor.x
                        && (f64::from(pos.y) / scale).round() as i32 == monitor.y)
            })
        })
}

fn see_through(app: &AppHandle) -> bool {
    let known = lock(&app.state::<RecordBarState>().layout).see_through;
    known.unwrap_or_else(crate::compositor::is_running)
}

fn edge(app: &AppHandle, scale: f64) -> i32 {
    if see_through(app) {
        (EDGE * valid_scale(scale)).round() as i32
    } else {
        0
    }
}

fn pill_size(app: &AppHandle, display: &Display) -> (u32, u32) {
    let edge = edge(app, display.scale);
    lock(&app.state::<RecordBarState>().layout)
        .pill
        .unwrap_or_else(|| {
            let scale = valid_scale(display.scale);
            let (width, height) = INITIAL_PILL;
            let edges = 2 * edge as u32;
            (
                (width * scale).round() as u32 + edges,
                (height * scale).round() as u32 + edges,
            )
        })
}

fn place(
    app: &AppHandle,
    window: &WebviewWindow,
    position: (i32, i32),
    size: (u32, u32),
    scale: f64,
) {
    lock(&app.state::<RecordBarState>().layout).note_place(position, Instant::now());
    let position = PhysicalPosition::new(position.0, position.1);
    let size = PhysicalSize::new(size.0, size.1);
    #[cfg(target_os = "linux")]
    move_and_resize(window, position, size);
    let _ = crate::overlay::place_window(window, position, size, scale);
}

#[cfg(target_os = "linux")]
fn move_and_resize(
    window: &WebviewWindow,
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
) {
    let target = window.clone();
    let _ = window.run_on_main_thread(move || {
        use gtk::prelude::WidgetExt;

        let Ok(window) = target.gtk_window() else {
            return;
        };
        if let Some(surface) = window.window().filter(|_| window.is_mapped()) {
            let scale = f64::from(surface.scale_factor());
            let position = position.to_logical::<i32>(scale);
            let size = size.to_logical::<i32>(scale);
            surface.move_resize(position.x, position.y, size.width, size.height);
        }
    });
}

pub fn show(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    status: &BarStatus,
) {
    if let Some(window) = app.get_webview_window(LABEL) {
        changed(app, status);
        let _ = crate::windows::show_without_focus(&window);
        return;
    }
    {
        let state = app.state::<RecordBarState>();
        let mut layout = lock(&state.layout);
        layout.menu = None;
        layout.up = false;
        layout.see_through = Some(crate::compositor::is_running());
    }
    let monitors = app.available_monitors().unwrap_or_default();
    let all: Vec<Display> = monitors.iter().map(display_of).collect();
    let recorded = monitor_for(monitor, &monitors);
    let recorded_key = recorded.map(key_of).unwrap_or_default();
    let memory = memory(app);
    let Some(display) = display_for(&memory, &all, &recorded_key) else {
        eprintln!("Grab-it: no display to show the recording toolbar on");
        return;
    };
    let is_recorded =
        !cfg!(any(target_os = "macos", target_os = "windows")) && display.key == recorded_key;
    let area = recorded.filter(|_| is_recorded).map(|recorded| {
        let (origin, area) = crate::webcam::screen_area(
            rect,
            image_size,
            (recorded.position().x, recorded.position().y),
            (recorded.size().width, recorded.size().height),
        );
        Area {
            x: origin.0,
            y: origin.1,
            width: area.0,
            height: area.1,
        }
    });
    let home = Home {
        display: display.clone(),
        spot: memory.spots.get(&display.key).copied(),
        recorded: area,
        edge: edge(app, display.scale),
    };
    let size = pill_size(app, display);
    let position = home.place(size);
    {
        let state = app.state::<RecordBarState>();
        let mut layout = lock(&state.layout);
        layout.home = Some(home);
        layout.dragged = false;
    }
    if let Err(err) = create(app, display, position, size) {
        eprintln!("Grab-it: could not show the recording toolbar: {err}");
    }
}

fn page_url(see_through: bool) -> &'static str {
    if see_through {
        "index.html#/recordbar"
    } else {
        "index.html#/recordbar?solid=1"
    }
}

fn create(
    app: &AppHandle,
    display: &Display,
    position: (i32, i32),
    size: (u32, u32),
) -> tauri::Result<()> {
    let scale = valid_scale(display.scale);
    let see_through = see_through(app);
    let url = page_url(see_through);
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()));
    let builder = if see_through {
        builder.transparent(true)
    } else {
        builder.background_color(SOLID)
    };
    let window = builder
        .e2e_browser_args()
        .title("Grab-it recording")
        .inner_size(f64::from(size.0) / scale, f64::from(size.1) / scale)
        .decorations(false)
        .resizable(cfg!(target_os = "linux"))
        .min_inner_size(1.0, 1.0)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .content_protected(true)
        .focused(false)
        .accept_first_mouse(true)
        .shadow(false)
        .visible(false)
        .build()?;
    place(app, &window, position, size, scale);
    #[cfg(target_os = "linux")]
    if !see_through {
        let unseen = window.clone();
        window.run_on_main_thread(move || crate::compositor::cut(&unseen, &[]))?;
    }
    let handle = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Moved(position) = event {
            moved(&handle, *position);
        }
    });
    crate::windows::show_without_focus(&window)
}

fn moved(app: &AppHandle, position: PhysicalPosition<i32>) {
    let state = app.state::<RecordBarState>();
    let size = {
        let mut layout = lock(&state.layout);
        if layout.placed_itself((position.x, position.y), Instant::now()) || layout.menu.is_some() {
            return;
        }
        layout.dragged = true;
        layout.pill
    };
    let generation = state.saves.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(SAVE_DELAY);
        if app.state::<RecordBarState>().saves.load(Ordering::SeqCst) != generation {
            return;
        }
        let Some(size) = size.or_else(|| {
            app.get_webview_window(LABEL)
                .and_then(|window| window.outer_size().ok())
                .map(|size| (size.width, size.height))
        }) else {
            return;
        };
        let bar = Area {
            x: position.x,
            y: position.y,
            width: size.0,
            height: size.1,
        };
        let scale = app
            .get_webview_window(LABEL)
            .and_then(|window| window.scale_factor().ok())
            .unwrap_or(1.0);
        let all = displays(&app);
        let Some((bar, display)) = display_under(bar, scale, &all) else {
            return;
        };
        let spot = spot_of(bar, display);
        let key = display.key.clone();
        remember(&app, |memory| {
            memory.spots.insert(key.clone(), spot);
            memory.last_display = Some(key);
        });
    });
}

pub fn changed(app: &AppHandle, status: &BarStatus) {
    let listening = [LABEL, crate::record_frame::LABEL]
        .into_iter()
        .any(|label| app.get_webview_window(label).is_some());
    if listening {
        let _ = app.emit(RECORD_BAR_EVENT, status);
    }
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL)
        && let Err(err) = window.destroy()
    {
        eprintln!("Grab-it: could not close the recording toolbar: {err}");
    }
    *lock(&app.state::<RecordBarState>().layout) = Layout::default();
}

fn pill_area(app: &AppHandle, window: &WebviewWindow) -> Option<(Area, Display)> {
    let position = window.outer_position().ok()?;
    let (pill, menu, up) = {
        let state = app.state::<RecordBarState>();
        let layout = lock(&state.layout);
        (layout.pill, layout.menu, layout.up)
    };
    let size = window.outer_size().ok()?;
    let pill = pill.unwrap_or((size.width, size.height));
    let y = match menu {
        Some(menu) if up => position.y + menu as i32,
        _ => position.y,
    };
    let bar = Area {
        x: position.x,
        y,
        width: pill.0,
        height: pill.1,
    };
    let scale = window.scale_factor().unwrap_or(1.0);
    let all = displays(app);
    let (bar, display) = display_under(bar, scale, &all).or_else(|| Some((bar, all.first()?)))?;
    Some((bar, display.clone()))
}

fn display_under(bar: Area, scale: f64, displays: &[Display]) -> Option<(Area, &Display)> {
    #[cfg(target_os = "macos")]
    {
        display_in_points(bar, scale, displays)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = scale;
        displays
            .iter()
            .find(|display| display.work.contains(bar.centre()))
            .or_else(|| displays.iter().find(|display| display.work.overlaps(&bar)))
            .map(|display| (bar, display))
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn display_in_points(bar: Area, scale: f64, displays: &[Display]) -> Option<(Area, &Display)> {
    let scale = valid_scale(scale);
    let points = |area: Area, scale: f64| {
        (
            f64::from(area.x) / scale,
            f64::from(area.y) / scale,
            f64::from(area.right()) / scale,
            f64::from(area.bottom()) / scale,
        )
    };
    let (left, top, right, bottom) = points(bar, scale);
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    let on = |display: &&Display| points(display.work, valid_scale(display.scale));
    let found = displays
        .iter()
        .find(|display| {
            let (l, t, r, b) = on(display);
            cx >= l && cx < r && cy >= t && cy < b
        })
        .or_else(|| {
            displays.iter().find(|display| {
                let (l, t, r, b) = on(display);
                left < r && l < right && top < b && t < bottom
            })
        })?;
    let ratio = valid_scale(found.scale) / scale;
    let px = |value: i32| (f64::from(value) * ratio).round() as i32;
    let len = |value: u32| (f64::from(value) * ratio).round() as u32;
    Some((
        Area {
            x: px(bar.x),
            y: px(bar.y),
            width: len(bar.width),
            height: len(bar.height),
        },
        found,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BarLayout {
    pub up: bool,
    pub shown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BarExtra {
    pub height: f64,
    pub gap: f64,
    pub left: f64,
    pub width: f64,
    pub radius: f64,
    pub over_area: bool,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn shape_of(pill: (f64, f64), extra: Option<BarExtra>, up: bool) -> Vec<crate::compositor::Strip> {
    let px = |length: f64| length.round() as i32;
    let (width, height) = (px(pill.0), px(pill.1));
    let below = extra.map(|extra| {
        let tall = px(extra.height);
        let box_height = tall - px(extra.gap);
        let top = if up { 0 } else { height + px(extra.gap) };
        let place = (px(extra.left), top, px(extra.width), box_height);
        (tall, crate::compositor::rounded(place, px(extra.radius)))
    });
    let top = below.as_ref().filter(|_| up).map_or(0, |(tall, _)| *tall);
    let mut strips = crate::compositor::rounded((0, top, width, height), PILL_RADIUS);
    strips.extend(below.into_iter().flat_map(|(_, strips)| strips));
    strips
}

#[tauri::command]
#[specta::specta]
pub fn record_bar_fit(
    width: f64,
    height: f64,
    extra: Option<BarExtra>,
    app: AppHandle,
) -> Result<BarLayout, String> {
    let window = app
        .get_webview_window(LABEL)
        .ok_or("the recording toolbar is not open")?;
    let (bar, display) = pill_area(&app, &window).ok_or("the recording toolbar is off screen")?;
    let (home, dragged) = {
        let state = app.state::<RecordBarState>();
        let layout = lock(&state.layout);
        (layout.home.clone(), layout.dragged)
    };
    let resting = home.as_ref().filter(|_| !dragged);
    let display = resting.map_or(display, |home| home.display.clone());
    let scale = valid_scale(display.scale);
    let physical = |points: f64| (points.max(1.0) * scale).round() as u32;
    let pill = (physical(width), physical(height));
    let anchored = match resting {
        Some(home) => home.place(pill),
        None if pill == (bar.width, bar.height) => (bar.x, bar.y),
        None => position_at(Some(spot_of(bar, &display)), pill, &display),
    };
    let edge = edge(&app, display.scale);
    let placed = Area {
        x: anchored.0,
        y: anchored.1,
        width: pill.0,
        height: pill.1,
    };
    let recorded = home
        .filter(|home| home.display.key == display.key)
        .and_then(|home| home.recorded);
    let side =
        |extra: &BarExtra| side_for(placed, physical(extra.height), recorded, display.work, edge);
    let shown = extra
        .map(|extra| (extra, side(&extra)))
        .filter(|(extra, side)| side.free || extra.over_area);
    let menu = shown.map(|(extra, _)| physical(extra.height));
    let up = shown.is_some_and(|(_, side)| side.up);
    {
        let state = app.state::<RecordBarState>();
        let mut layout = lock(&state.layout);
        layout.pill = Some(pill);
        layout.menu = menu;
        layout.up = up;
    }
    let (position, size) = match menu {
        Some(menu) if up => (
            (anchored.0, anchored.1 - menu as i32),
            (pill.0, pill.1 + menu),
        ),
        Some(menu) => (anchored, (pill.0, pill.1 + menu)),
        None => (anchored, pill),
    };
    place(&app, &window, position, size, scale);
    #[cfg(target_os = "linux")]
    if !see_through(&app) {
        let strips = shape_of((width, height), shown.map(|(extra, _)| extra), up);
        crate::compositor::cut(&window, &strips);
    }
    Ok(BarLayout {
        up,
        shown: shown.is_some(),
    })
}

#[tauri::command]
#[specta::specta]
pub fn record_bar_remember(
    centre: CssPoint,
    window: WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    if !(centre.x.is_finite() && centre.y.is_finite()) {
        return Err("the toolbar's centre is not a point".into());
    }
    let origin = window.outer_position().map_err(|err| err.to_string())?;
    let scale = valid_scale(window.scale_factor().map_err(|err| err.to_string())?);
    let physical = (
        origin.x + (centre.x * scale).round() as i32,
        origin.y + (centre.y * scale).round() as i32,
    );
    let all = displays(&app);
    let display = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|monitor| display_of(&monitor))
        .or_else(|| {
            all.iter()
                .find(|display| display.work.contains(physical))
                .cloned()
        })
        .ok_or("the toolbar is on no display")?;
    let bar = pill_around(physical, pill_size(&app, &display));
    let spot = spot_of(bar, &display);
    let key = display.key.clone();
    remember(&app, |memory| {
        memory.spots.insert(key.clone(), spot);
        memory.last_display = Some(key);
    });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn record_bar_reset(app: AppHandle) {
    remember(&app, |memory| *memory = Memory::default());
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    let Some((bar, display)) = pill_area(&app, &window) else {
        return;
    };
    let edge = edge(&app, display.scale);
    let (menu, up, home) = {
        let state = app.state::<RecordBarState>();
        let mut layout = lock(&state.layout);
        let recorded = layout
            .home
            .take()
            .filter(|home| home.display.key == display.key)
            .and_then(|home| home.recorded);
        let home = Home {
            display: display.clone(),
            spot: None,
            recorded,
            edge,
        };
        layout.home = Some(home.clone());
        layout.dragged = false;
        (layout.menu, layout.up, home)
    };
    let position = home.place((bar.width, bar.height));
    let size = window
        .outer_size()
        .map(|size| (size.width, size.height))
        .unwrap_or((bar.width, bar.height));
    let y = match menu {
        Some(menu) if up => position.1 - menu as i32,
        _ => position.1,
    };
    place(&app, &window, (position.0, y), size, display.scale);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: Area = Area {
        x: 0,
        y: 25,
        width: 1920,
        height: 1055,
    };

    fn display(key: &str, work: Area, scale: f64) -> Display {
        Display {
            key: key.into(),
            work,
            scale,
        }
    }

    #[test]
    fn opens_at_the_top_centre_without_a_saved_spot() {
        let built_in = display("eDP-1", WORK, 1.0);
        assert_eq!(position_at(None, (300, 60), &built_in), (810, 37));
    }

    #[test]
    fn a_move_grab_it_made_is_never_taken_for_a_drag_however_late_it_is_reported() {
        let start = Instant::now();
        let late = start + Duration::from_secs(5);
        let mut layout = Layout::default();
        assert!(!layout.placed_itself((754, 12), start));
        layout.note_place((754, 601), start);
        layout.note_place((754, 12), start);
        assert!(layout.placed_itself((300, 300), start + Duration::from_millis(100)));
        assert!(layout.placed_itself((754, 601), late));
        assert!(layout.placed_itself((754, 13), late));
        assert!(!layout.placed_itself((700, 13), late));
    }

    #[test]
    fn stays_centred_and_clear_of_the_area_whatever_its_size() {
        let mut home = Home {
            display: display("eDP-1", WORK, 1.0),
            spot: None,
            recorded: None,
            edge: 0,
        };
        for width in [70, 300, 470] {
            let (x, _) = home.place((width, 70));
            assert_eq!(x + width as i32 / 2, 960);
        }
        home.recorded = Some(Area {
            x: 600,
            y: 90,
            width: 700,
            height: 500,
        });
        assert_eq!(home.place((300, 50)), (810, 37));
        assert_eq!(home.place((300, 70)), (810, 602));
        assert_eq!(home.place((470, 70)), (725, 602));
    }

    #[test]
    fn a_see_through_edge_may_reach_over_the_area_but_the_pill_may_not() {
        let mut home = Home {
            display: display("eDP-1", WORK, 1.0),
            spot: None,
            recorded: Some(Area {
                x: 600,
                y: 90,
                width: 700,
                height: 500,
            }),
            edge: 10,
        };
        assert_eq!(home.place((320, 70)), (800, 27));
        home.recorded = Some(Area {
            x: 600,
            y: 80,
            width: 700,
            height: 500,
        });
        assert_eq!(home.place((320, 70)), (800, 582));
    }

    #[test]
    fn the_menu_opens_on_the_side_that_is_not_recorded() {
        let pill = |y| Area {
            x: 800,
            y,
            width: 300,
            height: 60,
        };
        let recorded = Area {
            x: 600,
            y: 400,
            width: 700,
            height: 300,
        };
        let side = |y, extra, recorded, edge| {
            let side = side_for(pill(y), extra, recorded, WORK, edge);
            (side.up, side.free)
        };
        assert_eq!(side(100, 200, None, 0), (false, true));
        assert_eq!(side(900, 170, None, 0), (true, true));
        assert_eq!(side(328, 200, Some(recorded), 0), (true, true));
        assert_eq!(side(712, 200, Some(recorded), 0), (false, true));
        assert_eq!(side(100, 400, Some(recorded), 0), (false, false));
        assert_eq!(side(166, 180, Some(recorded), 0), (false, false));
        assert_eq!(side(166, 180, Some(recorded), 10), (false, true));
    }

    #[test]
    fn without_a_compositor_only_the_pill_and_what_it_opened_are_covered() {
        let covers = |strips: &[crate::compositor::Strip], x: i32, y: i32| {
            strips.iter().any(|(left, top, width, height)| {
                (*left..left + width).contains(&x) && (*top..top + height).contains(&y)
            })
        };
        let alone = shape_of((400.0, 50.0), None, false);
        assert!(covers(&alone, 200, 0) && covers(&alone, 0, 25));
        assert!(!covers(&alone, 0, 0) && !covers(&alone, 200, 50));
        let tip = BarExtra {
            height: 34.0,
            gap: 6.0,
            left: 250.0,
            width: 100.0,
            radius: 8.0,
            over_area: false,
        };
        let below = shape_of((400.0, 50.0), Some(tip), false);
        assert!(covers(&below, 300, 56) && covers(&below, 300, 83));
        assert!(!covers(&below, 300, 53) && !covers(&below, 200, 70));
        let above = shape_of((400.0, 50.0), Some(tip), true);
        assert!(covers(&above, 300, 0) && covers(&above, 200, 34));
        assert!(!covers(&above, 300, 30) && !covers(&above, 200, 10));
    }

    #[test]
    fn the_page_is_told_when_nothing_can_be_seen_through() {
        assert_eq!(page_url(true), "index.html#/recordbar");
        assert_eq!(page_url(false), "index.html#/recordbar?solid=1");
    }

    #[test]
    fn a_spot_is_measured_from_the_nearest_corner_in_points() {
        let retina = display("Built-in", WORK, 2.0);
        let bar = Area {
            x: 1920 - 300 - 40,
            y: 25 + 1055 - 60 - 30,
            width: 300,
            height: 60,
        };
        let spot = spot_of(bar, &retina);
        assert_eq!(
            spot,
            Spot {
                corner: Corner::BottomRight,
                dx: 20.0,
                dy: 15.0,
            }
        );
        assert_eq!(position_at(Some(spot), (300, 60), &retina), (bar.x, bar.y));
    }

    #[test]
    fn a_spot_keeps_its_corner_when_the_resolution_changes() {
        let spot = spot_of(
            Area {
                x: 1500,
                y: 100,
                width: 300,
                height: 60,
            },
            &display("DELL", WORK, 1.0),
        );
        assert_eq!(spot.corner, Corner::TopRight);
        let bigger = display(
            "DELL",
            Area {
                x: 0,
                y: 25,
                width: 2560,
                height: 1415,
            },
            1.0,
        );
        assert_eq!(
            position_at(Some(spot), (300, 60), &bigger),
            (2560 - 120 - 300, 100)
        );
    }

    #[test]
    fn a_spot_off_the_work_area_is_pulled_back_onto_it() {
        let spot = Spot {
            corner: Corner::TopLeft,
            dx: 5000.0,
            dy: 5000.0,
        };
        assert_eq!(
            position_at(Some(spot), (300, 60), &display("x", WORK, 1.0)),
            (1920 - 300, 25 + 1055 - 60)
        );
    }

    #[test]
    fn opens_on_the_display_it_was_last_left_on_while_that_is_connected() {
        let displays = [
            display("eDP-1", WORK, 1.0),
            display(
                "DELL",
                Area {
                    x: 1920,
                    y: 0,
                    width: 2560,
                    height: 1440,
                },
                1.0,
            ),
        ];
        let mut memory = Memory::default();
        assert_eq!(display_for(&memory, &displays, "DELL").unwrap().key, "DELL");
        memory.last_display = Some("eDP-1".into());
        assert_eq!(
            display_for(&memory, &displays, "DELL").unwrap().key,
            "eDP-1"
        );
        memory.last_display = Some("LG".into());
        assert_eq!(display_for(&memory, &displays, "DELL").unwrap().key, "DELL");
        assert_eq!(
            display_for(&memory, &displays, "gone").unwrap().key,
            "eDP-1"
        );
        assert!(display_for(&memory, &[], "DELL").is_none());
    }

    #[test]
    fn a_toolbar_on_the_recorded_area_is_moved_to_its_nearest_side() {
        let recorded = Area {
            x: 400,
            y: 200,
            width: 800,
            height: 500,
        };
        assert_eq!(
            clear_of((810, 300), (300, 60), recorded, WORK, 1.0, 0),
            (810, 128)
        );
        assert_eq!(
            clear_of((810, 600), (300, 60), recorded, WORK, 1.0, 0),
            (810, 712)
        );
    }

    #[test]
    fn a_toolbar_clear_of_the_area_stays_where_it_is() {
        let recorded = Area {
            x: 400,
            y: 200,
            width: 800,
            height: 500,
        };
        assert_eq!(
            clear_of((810, 37), (300, 60), recorded, WORK, 1.0, 0),
            (810, 37)
        );
    }

    #[test]
    fn a_toolbar_goes_above_or_beside_an_area_with_no_room_below() {
        let tall = Area {
            x: 400,
            y: 300,
            width: 800,
            height: 780,
        };
        assert_eq!(
            clear_of((810, 400), (300, 60), tall, WORK, 1.0, 0),
            (810, 228)
        );
        let full_height = Area {
            x: 0,
            y: 25,
            width: 1200,
            height: 1055,
        };
        assert_eq!(
            clear_of((810, 400), (300, 60), full_height, WORK, 1.0, 0),
            (1212, 400)
        );
    }

    #[test]
    fn a_full_screen_recording_leaves_the_toolbar_where_it_is() {
        assert_eq!(
            clear_of((810, 37), (300, 60), WORK, WORK, 1.0, 0),
            (810, 37)
        );
    }

    #[test]
    fn the_setup_toolbar_opens_centred_where_the_recording_toolbar_would() {
        let retina = display("Built-in", WORK, 2.0);
        let position = position_at(None, (600, 120), &retina);
        assert_eq!(
            centre_in_css(position, (600, 120), (0, 0), 2.0),
            (480.0, 54.5)
        );
        assert_eq!(
            centre_in_css((2000, 100), (300, 60), (1920, 0), 1.0),
            (230.0, 130.0)
        );
    }

    #[test]
    fn a_dragged_setup_toolbar_leaves_the_spot_the_recording_toolbar_opens_at() {
        let built_in = display("eDP-1", WORK, 1.0);
        let size = (300, 60);
        let bar = pill_around((400, 900), size);
        assert_eq!(
            bar,
            Area {
                x: 250,
                y: 870,
                width: 300,
                height: 60,
            }
        );
        let spot = spot_of(bar, &built_in);
        assert_eq!(spot.corner, Corner::BottomLeft);
        let position = position_at(Some(spot), size, &built_in);
        assert_eq!(position, (250, 870));
        assert_eq!(centre_in_css(position, size, (0, 0), 1.0), (400.0, 900.0));
    }

    #[test]
    fn css_points_use_the_frontend_spelling() {
        let point: CssPoint = serde_json::from_str(r#"{"x": 12.5, "y": 40}"#).unwrap();
        assert_eq!(point, CssPoint { x: 12.5, y: 40.0 });
        assert_eq!(
            serde_json::to_value(point).unwrap(),
            serde_json::json!({"x": 12.5, "y": 40.0})
        );
    }

    #[test]
    fn the_memory_file_reads_back_what_was_saved() {
        let mut memory = Memory {
            last_display: Some("eDP-1".into()),
            ..Memory::default()
        };
        memory.spots.insert(
            "eDP-1".into(),
            Spot {
                corner: Corner::BottomLeft,
                dx: 24.0,
                dy: 16.5,
            },
        );
        let json = serde_json::to_string(&memory).unwrap();
        assert!(json.contains(r#""lastDisplay":"eDP-1""#));
        assert!(json.contains(r#""corner":"bottomLeft""#));
        assert_eq!(serde_json::from_str::<Memory>(&json).unwrap(), memory);
        assert_eq!(
            serde_json::from_str::<Memory>("{}").unwrap(),
            Memory::default()
        );
    }

    #[test]
    fn the_toolbar_is_found_on_a_display_of_another_scale_in_points() {
        let main = display(
            "main",
            Area {
                x: 0,
                y: 0,
                width: 6400,
                height: 3600,
            },
            2.0,
        );
        let side = display(
            "side",
            Area {
                x: 3200,
                y: 0,
                width: 1920,
                height: 1080,
            },
            1.0,
        );
        let all = [main.clone(), side.clone()];
        let on_side = Area {
            x: 4000,
            y: 500,
            width: 300,
            height: 60,
        };
        let (bar, found) = display_in_points(on_side, 1.0, &all).unwrap();
        assert_eq!(found.key, "side");
        assert_eq!(bar, on_side);
        let on_main = Area {
            x: 2000,
            y: 1000,
            width: 600,
            height: 120,
        };
        let (bar, found) = display_in_points(on_main, 2.0, &all).unwrap();
        assert_eq!(found.key, "main");
        assert_eq!(bar, on_main);
        let crossing = Area {
            x: 8000,
            y: 1000,
            width: 600,
            height: 120,
        };
        let (bar, found) = display_in_points(crossing, 2.0, &all).unwrap();
        assert_eq!(found.key, "side");
        assert_eq!(
            bar,
            Area {
                x: 4000,
                y: 500,
                width: 300,
                height: 60,
            }
        );
        let off = Area {
            x: -5000,
            y: -5000,
            width: 300,
            height: 60,
        };
        assert_eq!(display_in_points(off, 1.0, &all), None);
    }

    #[test]
    fn the_pointer_is_found_on_a_display_of_another_scale_in_points() {
        let main = Area {
            x: 0,
            y: 0,
            width: 6400,
            height: 3600,
        };
        let above = Area {
            x: 640,
            y: -1080,
            width: 2560,
            height: 1080,
        };
        let right = Area {
            x: 6400,
            y: 0,
            width: 3840,
            height: 2160,
        };
        let on_above = (2000.0, -1000.0);
        assert!(pointer_in_points(on_above, 2.0, above, 1.0));
        assert!(!pointer_in_points(on_above, 2.0, main, 2.0));
        assert!(!pointer_in_points(on_above, 2.0, right, 2.0));
        let on_right = (8000.0, 1000.0);
        assert!(pointer_in_points(on_right, 2.0, right, 2.0));
        assert!(!pointer_in_points(on_right, 2.0, main, 2.0));
        let on_main = (6398.0, 20.0);
        assert!(pointer_in_points(on_main, 2.0, main, 2.0));
        assert!(!pointer_in_points(on_main, 2.0, above, 1.0));
    }
}
