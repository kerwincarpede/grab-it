use std::{
    path::Path,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use tauri::{Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::rt::{AppHandle, WebviewWindow};
use crate::{
    actions,
    cli::OpenTarget,
    editor::{Claim, EditorState},
    editor_size, hotkeys, pin, quick,
    recording_editor::RecordingEditorState,
};

pub trait E2eBrowserArgs {
    #[must_use]
    fn e2e_browser_args(self) -> Self;
}

impl<R: Runtime, M: Manager<R>> E2eBrowserArgs for WebviewWindowBuilder<'_, R, M> {
    fn e2e_browser_args(self) -> Self {
        #[cfg(all(feature = "e2e", target_os = "windows"))]
        if let Ok(args) = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
            && !args.trim().is_empty()
        {
            return self.additional_browser_args(&with_wry_browser_args(&args));
        }
        self
    }
}

#[cfg(any(all(feature = "e2e", target_os = "windows"), test))]
const WRY_DISABLED_FEATURES: &str = "msWebOOUI,msPdfOOUI,msSmartScreenProtection";

#[cfg(any(all(feature = "e2e", target_os = "windows"), test))]
fn with_wry_browser_args(args: &str) -> String {
    const SWITCH: &str = "--disable-features=";
    let mut features: Vec<&str> = Vec::new();
    let mut rest: Vec<&str> = Vec::new();
    let mut position = None;
    for arg in args.split_whitespace() {
        match arg.strip_prefix(SWITCH) {
            Some(value) => {
                position.get_or_insert(rest.len());
                features.extend(value.split(',').filter(|name| !name.is_empty()));
            }
            None => rest.push(arg),
        }
    }
    for name in WRY_DISABLED_FEATURES.split(',') {
        if !features.contains(&name) {
            features.push(name);
        }
    }
    let disable = format!("{SWITCH}{}", features.join(","));
    rest.insert(position.unwrap_or(rest.len()), &disable);
    rest.join(" ")
}

pub const MAIN_LABEL: &str = "main";
pub const MAIN_NAVIGATE_EVENT: &str = "main-navigate";
pub const EDITOR_LABEL_PREFIX: &str = "editor-";
pub const RECORDING_LABEL_PREFIX: &str = "recording-";

pub fn open(app: &AppHandle, target: OpenTarget) -> tauri::Result<()> {
    match target {
        OpenTarget::Settings => show_settings(app),
        OpenTarget::Library => show_library(app),
        OpenTarget::Welcome => show_welcome(app),
        OpenTarget::Region => {
            actions::start(app, actions::Action::Region);
            Ok(())
        }
        OpenTarget::AllInOne => {
            actions::start(app, actions::Action::AllInOne);
            Ok(())
        }
        OpenTarget::Text => {
            actions::start(app, actions::Action::Text);
            Ok(())
        }
        OpenTarget::Colour => {
            actions::start(app, actions::Action::Colour);
            Ok(())
        }
        OpenTarget::Repeat => {
            actions::start(app, actions::Action::Repeat);
            Ok(())
        }
        OpenTarget::Record => {
            actions::start(app, actions::Action::Record);
            Ok(())
        }
        OpenTarget::Steps => {
            actions::start(app, actions::Action::Steps);
            Ok(())
        }
        OpenTarget::Scroll => {
            actions::start(app, actions::Action::Scroll);
            Ok(())
        }
        OpenTarget::Guide(path) => match existing_file(&path) {
            Some(path) => crate::steps::show_guide(app, &path),
            None => Ok(()),
        },
        OpenTarget::Editor(path) => match existing_file(&path) {
            Some(path) => show_editor(app, &path),
            None => Ok(()),
        },
        OpenTarget::Quick(path) => {
            if let Some(path) = existing_file(&path) {
                let size = crate::picture::dimensions(&path).unwrap_or_default();
                quick::show(app, quick::QuickItem::capture(&path, size, false));
            }
            Ok(())
        }
        OpenTarget::Pin(path) => {
            if let Some(path) = existing_file(&path)
                && let Err(err) = pin::open(app, &path, false)
            {
                eprintln!("Grab-it: {err}");
            }
            Ok(())
        }
    }
}

fn existing_file(path: &Path) -> Option<std::path::PathBuf> {
    let found = Some(crate::library::canonical(path)).filter(|path| path.is_file());
    if found.is_none() {
        eprintln!("Grab-it: no capture at {}", path.display());
    }
    found
}

pub fn desktop_places_windows() -> bool {
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::*;
        gtk::is_initialized_main_thread()
            && gtk::gdk::Display::default()
                .is_some_and(|display| display.type_().name() == "GdkWaylandDisplay")
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[tauri::command]
#[specta::specta]
pub fn window_position_ignored() -> bool {
    desktop_places_windows()
}

pub const GUIDE_LABEL: &str = "guide";

fn guide_window_title(title: &str) -> String {
    let name = title.strip_prefix("Grab-it Guide ").unwrap_or(title);
    format!("{name} - Grab-it Guide")
}

pub fn show_guide(app: &AppHandle, title: &str) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(GUIDE_LABEL) {
        window.set_title(&guide_window_title(title))?;
        window.eval("window.location.reload()")?;
        return bring_to_front(&window);
    }
    WebviewWindowBuilder::new(
        app,
        GUIDE_LABEL,
        WebviewUrl::App("index.html#/guide".into()),
    )
    .e2e_browser_args()
    .title(guide_window_title(title))
    .inner_size(900.0, 760.0)
    .min_inner_size(560.0, 420.0)
    .center()
    .build()
    .map(|_| ())
}

const EDITOR_BASE_SIZE: (f64, f64) = (1200.0, 800.0);
const EDITOR_MIN_SIZE: (f64, f64) = (640.0, 420.0);
const EDITOR_TITLE_BAR: f64 = 40.0;
const CASCADE_STEP: f64 = 28.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Area {
    fn of(monitor: &tauri::Monitor) -> Self {
        let scale = monitor.scale_factor();
        let area = monitor.work_area();
        Self {
            x: f64::from(area.position.x) / scale,
            y: f64::from(area.position.y) / scale,
            width: f64::from(area.size.width) / scale,
            height: f64::from(area.size.height) / scale,
        }
    }

    fn room(self) -> (f64, f64) {
        (self.width, self.height - EDITOR_TITLE_BAR)
    }
}

fn editor_min_size(area: Option<Area>) -> (f64, f64) {
    let (width, height) = area.map_or(EDITOR_MIN_SIZE, Area::room);
    (
        EDITOR_MIN_SIZE.0.min(width.max(1.0)),
        EDITOR_MIN_SIZE.1.min(height.max(1.0)),
    )
}

fn editor_size(area: Option<Area>, remembered: Option<(u32, u32)>) -> (f64, f64) {
    let (width, height) = remembered.map_or(EDITOR_BASE_SIZE, |(width, height)| {
        (f64::from(width), f64::from(height))
    });
    let min = editor_min_size(area);
    let room = area.map_or((width, height), Area::room);
    (
        width.min(room.0).max(min.0).round(),
        height.min(room.1).max(min.1).round(),
    )
}

fn cascaded(from: (f64, f64), size: (f64, f64), area: Area) -> (f64, f64) {
    let along = |from: f64, size: f64, start: f64, length: f64| {
        let next = from + CASCADE_STEP;
        if next >= start && next + size <= start + length {
            next
        } else {
            start + (length - size).clamp(0.0, CASCADE_STEP)
        }
    };
    (
        along(from.0, size.0, area.x, area.width),
        along(from.1, size.1 + EDITOR_TITLE_BAR, area.y, area.height),
    )
}

fn last_editor(app: &AppHandle) -> Option<WebviewWindow> {
    app.webview_windows()
        .into_iter()
        .filter_map(|(label, window)| {
            let number: u32 = label.strip_prefix(EDITOR_LABEL_PREFIX)?.parse().ok()?;
            Some((number, window))
        })
        .filter(|(_, window)| !window.is_minimized().unwrap_or(true))
        .max_by_key(|(number, _)| *number)
        .map(|(_, window)| window)
}

fn same_size(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 2.0 && (a.1 - b.1).abs() < 2.0
}

fn fills(size: (f64, f64), area: Area) -> bool {
    size.0 >= area.width - 1.0 && size.1 >= area.room().1 - 1.0
}

#[cfg(any(not(target_os = "linux"), test))]
pub fn content_size(window: &WebviewWindow) -> Option<(f64, f64)> {
    let size = window
        .inner_size()
        .ok()?
        .to_logical::<f64>(window.scale_factor().ok()?);
    Some((size.width, size.height))
}

#[cfg(all(target_os = "linux", not(test)))]
pub fn content_size(window: &WebviewWindow) -> Option<(f64, f64)> {
    use gtk::prelude::GtkWindowExt;

    let (send, size) = std::sync::mpsc::channel();
    let target = window.clone();
    window
        .run_on_main_thread(move || {
            if let Ok(window) = target.gtk_window() {
                let _ = send.send(window.size());
            }
        })
        .ok()?;
    let (width, height) = size.recv_timeout(Duration::from_secs(1)).ok()?;
    Some((f64::from(width), f64::from(height)))
}

fn settled_size(window: &WebviewWindow) -> Option<(f64, f64)> {
    let odd = window.is_maximized().unwrap_or(true)
        || window.is_minimized().unwrap_or(true)
        || window.is_fullscreen().unwrap_or(true);
    if odd {
        return None;
    }
    let size = content_size(window)?;
    let area = window
        .current_monitor()
        .ok()
        .flatten()
        .map(|monitor| Area::of(&monitor));
    (!area.is_some_and(|area| fills(size, area))).then_some(size)
}

fn whole_size((width, height): (f64, f64)) -> (u32, u32) {
    (width.round() as u32, height.round() as u32)
}

struct EditorSize {
    known: (f64, f64),
    now: (f64, f64),
}

impl EditorSize {
    fn news(&mut self) -> Option<(f64, f64)> {
        if same_size(self.known, self.now) {
            return None;
        }
        self.known = self.now;
        Some(self.now)
    }
}

fn remember_editor_size(app: &AppHandle, size: &Mutex<EditorSize>) {
    let Some(news) = size.lock().unwrap_or_else(PoisonError::into_inner).news() else {
        return;
    };
    let Some(state) = app.try_state::<crate::commands::SettingsState>() else {
        return;
    };
    if let Err(err) = crate::commands::lock(&state).set_editor_window_size(whole_size(news)) {
        eprintln!("Grab-it: could not remember the editor's size: {err}");
    }
}

pub fn show_editor(app: &AppHandle, capture: &Path) -> tauri::Result<()> {
    static NEXT_EDITOR: AtomicU32 = AtomicU32::new(1);

    let state = app.state::<EditorState>();
    let label = format!(
        "{EDITOR_LABEL_PREFIX}{}",
        NEXT_EDITOR.fetch_add(1, Ordering::Relaxed)
    );
    match state.claim(&label, capture) {
        Claim::Taken => {}
        Claim::Opening => return Ok(()),
        Claim::OpenIn(other) => {
            if let Some(window) = app.get_webview_window(&other) {
                return bring_to_front(&window);
            }
            state.remove(&other);
            state.insert(&label, capture.to_path_buf());
        }
    }
    let before = last_editor(app);
    let area = match &before {
        Some(window) => window.current_monitor().ok().flatten(),
        None if cfg!(test) => None,
        None => app.primary_monitor().ok().flatten(),
    }
    .map(|monitor| Area::of(&monitor));
    let remembered = before
        .as_ref()
        .and_then(settled_size)
        .map(whole_size)
        .or_else(|| {
            app.try_state::<crate::commands::SettingsState>()
                .and_then(|state| crate::commands::lock(&state).get().editor.window_size)
        });
    let size = editor_size(area, remembered);
    let min = editor_min_size(area);
    let beside = before
        .filter(|_| !desktop_places_windows())
        .and_then(|window| {
            let at = window.outer_position().ok()?;
            let scale = window.scale_factor().ok()?;
            Some(cascaded(
                (f64::from(at.x) / scale, f64::from(at.y) / scale),
                size,
                area?,
            ))
        });
    let builder =
        WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html#/editor".into()))
            .e2e_browser_args()
            .title(crate::editor::editor_title(capture))
            .inner_size(size.0, size.1)
            .min_inner_size(min.0, min.1);
    let window = match beside {
        Some((x, y)) => builder.position(x, y),
        None => builder.center(),
    }
    .build();
    let window = match window {
        Ok(window) => window,
        Err(err) => {
            state.remove(&label);
            return Err(err);
        }
    };
    state.opened(&label);
    let app = app.clone();
    let sized = window.clone();
    let shown = Mutex::new(EditorSize {
        known: size,
        now: size,
    });
    window.on_window_event(move |event| match event {
        WindowEvent::Resized(_) => {
            if let Some(now) = settled_size(&sized) {
                shown.lock().unwrap_or_else(PoisonError::into_inner).now = now;
            }
        }
        WindowEvent::Focused(false) | WindowEvent::CloseRequested { .. } => {
            remember_editor_size(&app, &shown);
        }
        WindowEvent::Destroyed => {
            remember_editor_size(&app, &shown);
            app.state::<EditorState>().remove(&label);
        }
        _ => {}
    });
    bring_to_front(&window)
}

const EDITOR_BACKGROUND: tauri::webview::Color = tauri::webview::Color(0x16, 0x18, 0x1d, 255);

pub fn show_recording_editor(app: &AppHandle, recording: &Path) -> tauri::Result<()> {
    static NEXT_RECORDING: AtomicU32 = AtomicU32::new(1);

    let state = app.state::<RecordingEditorState>();
    if let Some(window) = state
        .label_for(recording)
        .and_then(|label| app.get_webview_window(&label))
    {
        return bring_to_front(&window);
    }

    let label = format!(
        "{RECORDING_LABEL_PREFIX}{}",
        NEXT_RECORDING.fetch_add(1, Ordering::Relaxed)
    );
    let configured = crate::library::current_save_folder(app).join(crate::record::RECORDINGS_DIR);
    state.register(&label, recording, &configured)?;
    let file_name = recording
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = editor_size::opening(app, primary_work_area(app));
    let builder = WebviewWindowBuilder::new(app, &label, crate::recording_player::page_url())
        .e2e_browser_args()
        .title(format!("{file_name} - Grab-it Recording Editor"))
        .background_color(EDITOR_BACKGROUND)
        .inner_size(size.width, size.height)
        .min_inner_size(editor_size::MIN.0, editor_size::MIN.1)
        .maximized(size.maximized)
        .center();
    let window = match builder.build() {
        Ok(window) => window,
        Err(err) => {
            state.remove(&label);
            return Err(err);
        }
    };
    let app = app.clone();
    let editor = window.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::CloseRequested { .. } => editor_size::remember(&editor),
        WindowEvent::Destroyed => app.state::<RecordingEditorState>().remove(&label),
        _ => {}
    });
    bring_to_front(&window)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainView {
    Library,
    Settings,
    AiSettings,
    Welcome,
    Updates,
}

impl MainView {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Library => "library",
            Self::Settings => "settings",
            Self::AiSettings => "ai-settings",
            Self::Welcome => "welcome",
            Self::Updates => "updates",
        }
    }
}

const MAIN_MIN_SIZE: (f64, f64) = (720.0, 480.0);
const MAIN_BASE_SIZE: (f64, f64) = (1180.0, 760.0);
const MAIN_MAX_SIZE: (f64, f64) = (1720.0, 1120.0);
const MAIN_SHARE: (f64, f64) = (0.8, 0.85);

fn primary_work_area(app: &AppHandle) -> Option<(f64, f64)> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    Some((
        f64::from(area.size.width) / scale,
        f64::from(area.size.height) / scale,
    ))
}

fn main_size(area: Option<(f64, f64)>) -> (f64, f64) {
    let Some((area_width, area_height)) = area else {
        return MAIN_BASE_SIZE;
    };
    let fit = |share: f64, area: f64, base: f64, max: f64, min: f64| {
        (area * share).clamp(base, max).min(area).max(min).round()
    };
    (
        fit(
            MAIN_SHARE.0,
            area_width,
            MAIN_BASE_SIZE.0,
            MAIN_MAX_SIZE.0,
            MAIN_MIN_SIZE.0,
        ),
        fit(
            MAIN_SHARE.1,
            area_height,
            MAIN_BASE_SIZE.1,
            MAIN_MAX_SIZE.1,
            MAIN_MIN_SIZE.1,
        ),
    )
}

pub fn show_main(app: &AppHandle, view: MainView) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(MAIN_LABEL) {
        window.emit(MAIN_NAVIGATE_EVENT, view.as_str())?;
        return bring_to_front(&window);
    }
    let (width, height) = main_size(primary_work_area(app));
    let builder = WebviewWindowBuilder::new(
        app,
        MAIN_LABEL,
        WebviewUrl::App(format!("index.html#/app/{}", view.as_str()).into()),
    )
    .e2e_browser_args()
    .title("Grab-it")
    .inner_size(width, height)
    .min_inner_size(MAIN_MIN_SIZE.0, MAIN_MIN_SIZE.1)
    .center();
    let builder = crate::webcam::allow_camera(builder);
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    let window = builder.build()?;
    if let Err(err) = crate::webcam::enable_media_streams(&window) {
        eprintln!("Grab-it: could not let Settings list the cameras: {err}");
    }
    let zoom = app
        .try_state::<crate::commands::SettingsState>()
        .map(|state| crate::commands::lock(&state).get().appearance.zoom())
        .unwrap_or_else(|| crate::settings::Appearance::default().zoom());
    set_zoom_now(&window, zoom);
    let handle = app.clone();
    window.on_window_event(move |event| match event {
        WindowEvent::Destroyed => hotkeys::resume(&handle),
        WindowEvent::Focused(true) => crate::library::find_returned_in_background(&handle),
        _ => {}
    });
    bring_to_front(&window)
}

pub fn show_without_focus(window: &WebviewWindow) -> tauri::Result<()> {
    #[cfg(all(target_os = "windows", not(test)))]
    return show_window(
        window,
        ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNOACTIVATE,
    );
    #[cfg(all(target_os = "linux", not(test)))]
    {
        use gtk::prelude::GtkWindowExt;

        let target = window.clone();
        window.run_on_main_thread(move || {
            if let Ok(window) = target.gtk_window() {
                window.set_focus_on_map(false);
            }
        })?;
    }
    #[cfg(not(all(target_os = "windows", not(test))))]
    window.show()
}

pub fn hide_unfocused(window: &WebviewWindow) -> tauri::Result<()> {
    #[cfg(all(target_os = "windows", not(test)))]
    return show_window(window, ::windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
    #[cfg(not(all(target_os = "windows", not(test))))]
    window.hide()
}

#[cfg(all(target_os = "windows", not(test)))]
fn show_window(
    window: &WebviewWindow,
    how: ::windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD,
) -> tauri::Result<()> {
    use ::windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::ShowWindow};

    let target = window.clone();
    window.run_on_main_thread(move || {
        if let Ok(hwnd) = target.hwnd() {
            unsafe {
                let _ = ShowWindow(HWND(hwnd.0), how);
            }
        }
    })
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn reopen(app: &AppHandle) -> tauri::Result<()> {
    match app.get_webview_window(MAIN_LABEL) {
        Some(window) => bring_to_front(&window),
        None => show_library(app),
    }
}

pub fn bring_to_front(window: &WebviewWindow) -> tauri::Result<()> {
    window.unminimize()?;
    window.show()?;
    window.set_focus()?;
    #[cfg(all(target_os = "macos", not(test)))]
    activate(window)?;
    Ok(())
}

#[cfg(all(target_os = "macos", not(test)))]
fn activate(window: &WebviewWindow) -> tauri::Result<()> {
    use objc2::runtime::AnyObject;

    const ACTIVATE_ALL_IGNORING_OTHERS: usize = 1 | 2;

    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(ns_window) = target.ns_window() else {
            return;
        };
        let ns_window = ns_window.cast::<AnyObject>();
        if ns_window.is_null() {
            return;
        }
        unsafe {
            let running: *mut AnyObject =
                objc2::msg_send![objc2::class!(NSRunningApplication), currentApplication];
            if !running.is_null() {
                let _: bool =
                    objc2::msg_send![running, activateWithOptions: ACTIVATE_ALL_IGNORING_OTHERS];
            }
            let none: *mut AnyObject = std::ptr::null_mut();
            let _: () = objc2::msg_send![ns_window, makeKeyAndOrderFront: none];
            let _: () = objc2::msg_send![ns_window, orderFrontRegardless];
        }
    })
}

pub fn apply_zoom(app: &AppHandle, zoom: f64) {
    let Some(window) = app.get_webview_window(MAIN_LABEL) else {
        return;
    };
    let (from, generation) = {
        let mut shown = lock_zoom();
        shown.generation += 1;
        (shown.zoom, shown.generation)
    };
    if from.is_none_or(|from| (from - zoom).abs() < 1e-3) {
        set_zoom_now(&window, zoom);
        return;
    }
    let from = from.unwrap_or(zoom);
    std::thread::spawn(move || {
        let start = Instant::now();
        loop {
            let progress = (start.elapsed().as_secs_f64() / ZOOM_EASE.as_secs_f64()).min(1.0);
            let step = eased_zoom(from, zoom, progress);
            {
                let mut shown = lock_zoom();
                if shown.generation != generation {
                    return;
                }
                if let Err(err) = window.set_zoom(step) {
                    eprintln!("Grab-it: could not set the text size: {err}");
                    return;
                }
                shown.zoom = Some(step);
            }
            if progress >= 1.0 {
                return;
            }
            std::thread::sleep(ZOOM_FRAME);
        }
    });
}

const ZOOM_EASE: Duration = Duration::from_millis(180);
const ZOOM_FRAME: Duration = Duration::from_millis(16);

struct ShownZoom {
    zoom: Option<f64>,
    generation: u64,
}

static SHOWN_ZOOM: Mutex<ShownZoom> = Mutex::new(ShownZoom {
    zoom: None,
    generation: 0,
});

fn lock_zoom() -> std::sync::MutexGuard<'static, ShownZoom> {
    SHOWN_ZOOM
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn set_zoom_now(window: &WebviewWindow, zoom: f64) {
    let mut shown = lock_zoom();
    shown.generation += 1;
    match window.set_zoom(zoom) {
        Ok(()) => shown.zoom = Some(zoom),
        Err(err) => eprintln!("Grab-it: could not set the text size: {err}"),
    }
}

fn eased_zoom(from: f64, to: f64, progress: f64) -> f64 {
    let progress = progress.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - progress).powi(3);
    from + (to - from) * eased
}

pub fn show_settings(app: &AppHandle) -> tauri::Result<()> {
    show_main(app, MainView::Settings)
}

pub fn show_library(app: &AppHandle) -> tauri::Result<()> {
    show_main(app, MainView::Library)
}

pub fn show_updates(app: &AppHandle) -> tauri::Result<()> {
    show_main(app, MainView::Updates)
}

pub fn show_welcome(app: &AppHandle) -> tauri::Result<()> {
    show_main(app, MainView::Welcome)
}

pub fn apply_dock_icon(app: &AppHandle, show: bool) {
    #[cfg(target_os = "macos")]
    {
        let policy = if show {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        if let Err(err) = app.set_activation_policy(policy) {
            eprintln!("Grab-it: could not change the Dock icon: {err}");
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (app, show);
}

#[cfg(target_os = "macos")]
pub fn round_corners(window: &WebviewWindow, radius: f64) -> tauri::Result<()> {
    use objc2::runtime::AnyObject;

    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(ns_window) = target.ns_window() else {
            return;
        };
        let ns_window = ns_window.cast::<AnyObject>();
        if ns_window.is_null() {
            return;
        }
        unsafe {
            let clear: *mut AnyObject = objc2::msg_send![objc2::class!(NSColor), clearColor];
            let _: () = objc2::msg_send![ns_window, setOpaque: false];
            let _: () = objc2::msg_send![ns_window, setBackgroundColor: clear];
            let view: *mut AnyObject = objc2::msg_send![ns_window, contentView];
            if view.is_null() {
                return;
            }
            let _: () = objc2::msg_send![view, setWantsLayer: true];
            let layer: *mut AnyObject = objc2::msg_send![view, layer];
            if layer.is_null() {
                return;
            }
            let _: () = objc2::msg_send![layer, setCornerRadius: radius];
            let _: () = objc2::msg_send![layer, setMasksToBounds: true];
            let _: () = objc2::msg_send![ns_window, invalidateShadow];
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Area, EDITOR_BASE_SIZE, EDITOR_MIN_SIZE, EditorSize, MAIN_BASE_SIZE, MAIN_MAX_SIZE,
        MAIN_MIN_SIZE, cascaded, eased_zoom, editor_min_size, editor_size, fills,
        guide_window_title, main_size, same_size,
    };

    #[test]
    fn a_guide_window_names_the_app_once() {
        assert_eq!(
            guide_window_title("Grab-it Guide 2026-01-02 03-04-05"),
            "2026-01-02 03-04-05 - Grab-it Guide"
        );
        assert_eq!(
            guide_window_title("Set up the printer"),
            "Set up the printer - Grab-it Guide"
        );
    }

    #[test]
    fn the_grab_it_window_opens_at_most_of_the_screen() {
        assert_eq!(main_size(Some((1512.0, 949.0))), (1210.0, 807.0));
        assert_eq!(main_size(Some((2560.0, 1415.0))), (1720.0, 1120.0));
        assert_eq!(main_size(Some((1920.0, 1040.0))), (1536.0, 884.0));
    }

    #[test]
    fn the_grab_it_window_never_opens_past_a_small_screen() {
        assert_eq!(main_size(Some((1024.0, 700.0))), (1024.0, 700.0));
        assert_eq!(main_size(Some((640.0, 400.0))), MAIN_MIN_SIZE);
        assert_eq!(main_size(None), MAIN_BASE_SIZE);
        assert!(MAIN_BASE_SIZE.0 <= MAIN_MAX_SIZE.0 && MAIN_BASE_SIZE.1 <= MAIN_MAX_SIZE.1);
    }

    const LAPTOP: Area = Area {
        x: 0.0,
        y: 25.0,
        width: 1440.0,
        height: 875.0,
    };

    #[test]
    fn the_editor_opens_at_its_own_size_or_the_one_it_was_left_at() {
        assert_eq!(editor_size(Some(LAPTOP), None), EDITOR_BASE_SIZE);
        assert_eq!(editor_size(None, None), EDITOR_BASE_SIZE);
        assert_eq!(editor_size(Some(LAPTOP), Some((900, 640))), (900.0, 640.0));
        assert_eq!(editor_size(None, Some((2400, 1300))), (2400.0, 1300.0));
    }

    #[test]
    fn the_editor_is_held_to_the_screen_it_opens_on() {
        assert_eq!(editor_size(Some(LAPTOP), Some((3000, 1900))), LAPTOP.room());
        assert_eq!(editor_size(Some(LAPTOP), Some((10, 0))), EDITOR_MIN_SIZE);
        let tiny = Area {
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 400.0,
        };
        assert_eq!(editor_size(Some(tiny), None), (600.0, 360.0));
        assert_eq!(editor_min_size(Some(tiny)), (600.0, 360.0));
        assert_eq!(editor_min_size(None), EDITOR_MIN_SIZE);
    }

    #[test]
    fn a_later_editor_opens_down_and_right_of_the_last_one() {
        let size = (900.0, 640.0);
        assert_eq!(cascaded((100.0, 90.0), size, LAPTOP), (128.0, 118.0));
        assert_eq!(cascaded((530.0, 90.0), size, LAPTOP), (28.0, 118.0));
        assert_eq!(cascaded((100.0, 230.0), size, LAPTOP), (128.0, 53.0));
        assert_eq!(cascaded((-900.0, 90.0), size, LAPTOP), (28.0, 118.0));
        assert_eq!(cascaded((0.0, 25.0), LAPTOP.room(), LAPTOP), (0.0, 25.0));
    }

    #[test]
    fn a_size_is_remembered_once_and_again_when_it_goes_back() {
        let mut size = EditorSize {
            known: (1200.0, 800.0),
            now: (1200.0, 800.0),
        };
        assert_eq!(size.news(), None);
        size.now = (1500.0, 900.0);
        assert_eq!(size.news(), Some((1500.0, 900.0)));
        assert_eq!(size.news(), None);
        size.now = (1200.0, 800.0);
        assert_eq!(size.news(), Some((1200.0, 800.0)));
    }

    #[test]
    fn a_window_that_fills_the_screen_is_not_a_size_to_remember() {
        assert!(fills((1440.0, 835.0), LAPTOP));
        assert!(!fills((1440.0, 700.0), LAPTOP));
        assert!(!fills((1200.0, 835.0), LAPTOP));
        assert!(same_size((1200.0, 800.0), (1201.0, 799.5)));
        assert!(!same_size((1200.0, 800.0), (1210.0, 800.0)));
    }

    #[test]
    fn the_zoom_eases_out_from_the_old_size_to_the_new() {
        assert_eq!(eased_zoom(1.1, 1.2, 0.0), 1.1);
        assert_eq!(eased_zoom(1.1, 1.2, 1.0), 1.2);
        let half = eased_zoom(1.0, 2.0, 0.5);
        assert!((half - 1.875).abs() < 1e-9, "{half}");
        assert_eq!(eased_zoom(1.0, 2.0, 1.5), 2.0);
        assert!(eased_zoom(1.2, 1.1, 0.5) < 1.2 && eased_zoom(1.2, 1.1, 0.5) > 1.1);
    }

    #[test]
    fn msedgedriver_browser_args_keep_the_features_wry_turns_off() {
        use super::with_wry_browser_args;

        assert_eq!(
            with_wry_browser_args(
                "--enable-automation --disable-features=IgnoreDuplicateNavs,Prewarm --remote-debugging-port=0"
            ),
            "--enable-automation \
             --disable-features=IgnoreDuplicateNavs,Prewarm,msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --remote-debugging-port=0"
        );
        assert_eq!(
            with_wry_browser_args("--remote-debugging-port=0"),
            "--remote-debugging-port=0 --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"
        );
        assert_eq!(
            with_wry_browser_args("--disable-features=msPdfOOUI  --disable-features=Prewarm"),
            "--disable-features=msPdfOOUI,Prewarm,msWebOOUI,msSmartScreenProtection"
        );
    }
}
