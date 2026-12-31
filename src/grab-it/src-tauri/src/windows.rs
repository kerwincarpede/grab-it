use std::{
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use tauri::{Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::rt::{AppHandle, WebviewWindow};
use crate::{
    actions, cli::OpenTarget, editor::EditorState, editor_size, hotkeys, pin, quick,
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
                let size = image::image_dimensions(&path).unwrap_or_default();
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
    match std::fs::canonicalize(path) {
        Ok(path) if path.is_file() => Some(path),
        _ => {
            eprintln!("Grab-it: no capture at {}", path.display());
            None
        }
    }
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

pub fn show_guide(app: &AppHandle, title: &str) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(GUIDE_LABEL) {
        window.set_title(&format!("{title} - Grab-it Guide"))?;
        window.eval("window.location.reload()")?;
        return bring_to_front(&window);
    }
    WebviewWindowBuilder::new(
        app,
        GUIDE_LABEL,
        WebviewUrl::App("index.html#/guide".into()),
    )
    .e2e_browser_args()
    .title(format!("{title} - Grab-it Guide"))
    .inner_size(900.0, 760.0)
    .min_inner_size(560.0, 420.0)
    .center()
    .build()
    .map(|_| ())
}

pub fn show_editor(app: &AppHandle, capture: &Path) -> tauri::Result<()> {
    static NEXT_EDITOR: AtomicU32 = AtomicU32::new(1);

    let state = app.state::<EditorState>();
    if let Some(window) = state
        .label_for(capture)
        .and_then(|label| app.get_webview_window(&label))
    {
        return bring_to_front(&window);
    }

    let label = format!(
        "{EDITOR_LABEL_PREFIX}{}",
        NEXT_EDITOR.fetch_add(1, Ordering::Relaxed)
    );
    state.insert(&label, capture.to_path_buf());
    let window =
        WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html#/editor".into()))
            .e2e_browser_args()
            .title(crate::editor::editor_title(capture))
            .inner_size(1100.0, 760.0)
            .min_inner_size(640.0, 420.0)
            .center()
            .build();
    let window = match window {
        Ok(window) => window,
        Err(err) => {
            state.remove(&label);
            return Err(err);
        }
    };
    let app = app.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            app.state::<EditorState>().remove(&label);
        }
    });
    bring_to_front(&window)
}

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
    let window =
        WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html#/recording".into()))
            .e2e_browser_args()
            .title(format!("{file_name} - Grab-it Recording Editor"))
            .inner_size(size.width, size.height)
            .min_inner_size(editor_size::MIN.0, editor_size::MIN.1)
            .maximized(size.maximized)
            .center()
            .build();
    let window = match window {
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
    use super::{MAIN_BASE_SIZE, MAIN_MAX_SIZE, MAIN_MIN_SIZE, eased_zoom, main_size};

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
