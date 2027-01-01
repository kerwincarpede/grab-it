use image::RgbaImage;
use xcap::Window;

#[cfg(target_os = "linux")]
pub use crate::x11_monitors::Monitor;
#[cfg(not(target_os = "linux"))]
pub use xcap::Monitor;

use crate::capture::{Foreground, Rect, Tile, stitch};

#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub id: u32,
    pub app_name: String,
    pub title: String,
    pub rect: Rect,
}

fn err(context: &str, error: impl std::fmt::Display) -> String {
    format!("{context}: {error}")
}

fn monitor_rect(monitor: &Monitor) -> Result<Rect, String> {
    let read = |e| err("could not read a monitor", e);
    Ok(Rect {
        x: monitor.x().map_err(read)?,
        y: monitor.y().map_err(read)?,
        width: monitor.width().map_err(read)?,
        height: monitor.height().map_err(read)?,
    })
}

pub(crate) fn monitor_size(monitor: &Monitor) -> Option<(u32, u32)> {
    #[cfg(target_os = "linux")]
    let now = Monitor::all()
        .ok()?
        .into_iter()
        .find(|now| now.id() == monitor.id())?;
    #[cfg(target_os = "linux")]
    let monitor = &now;
    let rect = monitor_rect(monitor).ok()?;
    Some((rect.width, rect.height))
}

fn monitor_info(index: usize, monitor: &Monitor) -> Result<MonitorInfo, String> {
    let scale_factor = monitor.scale_factor().map(f64::from).unwrap_or(1.0);
    let rect = monitor_rect(monitor)?;
    Ok(MonitorInfo {
        index,
        name: monitor
            .name()
            .unwrap_or_else(|_| format!("Monitor {}", index + 1)),
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
        scale_factor,
        is_primary: monitor.is_primary().unwrap_or(false),
    })
}

fn all_monitors() -> Result<Vec<Monitor>, String> {
    let monitors = Monitor::all().map_err(|e| err("could not list monitors", e))?;
    if monitors.is_empty() {
        return Err("no monitors found".into());
    }
    Ok(monitors)
}

pub fn monitors() -> Result<Vec<MonitorInfo>, String> {
    all_monitors()?
        .iter()
        .enumerate()
        .map(|(index, monitor)| monitor_info(index, monitor))
        .collect()
}

fn monitor_image(monitor: &Monitor, context: &str) -> Result<RgbaImage, String> {
    #[cfg(feature = "e2e")]
    if let Some(image) = fixture::stand_in(|| {
        let size = monitor
            .width()
            .and_then(|width| Ok((width, monitor.height()?)));
        size.map_err(|e| e.to_string())
    }) {
        return image.map_err(|e| err(context, e));
    }
    #[cfg(target_os = "linux")]
    if crate::x11_shm::should_use()
        && let Ok(output_id) = monitor.id()
        && let Ok(image) = crate::x11_shm::capture_output(output_id)
    {
        return Ok(image);
    }
    monitor.capture_image().map_err(|e| err(context, e))
}

fn window_image(window: &Window, context: &str) -> Result<RgbaImage, String> {
    #[cfg(feature = "e2e")]
    if let Some(image) = fixture::stand_in(|| {
        let size = window
            .width()
            .and_then(|width| Ok((width, window.height()?)));
        size.map_err(|e| e.to_string())
    }) {
        return image.map_err(|e| err(context, e));
    }
    window.capture_image().map_err(|e| err(context, e))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn using_e2e_fixture() -> bool {
    #[cfg(feature = "e2e")]
    {
        fixture::active()
    }
    #[cfg(not(feature = "e2e"))]
    {
        false
    }
}

#[cfg(all(feature = "bench", target_os = "linux"))]
pub fn capture_monitors_xcap() -> Result<Vec<(MonitorInfo, RgbaImage)>, String> {
    let listed = xcap::Monitor::all().map_err(|e| err("could not list monitors", e))?;
    all_monitors()?
        .iter()
        .enumerate()
        .zip(&listed)
        .map(|((index, monitor), xcap)| {
            let image = xcap
                .capture_image()
                .map_err(|e| err("could not capture the screen", e))?;
            Ok((monitor_info(index, monitor)?, image))
        })
        .collect()
}

pub fn capture_monitors() -> Result<Vec<(MonitorInfo, RgbaImage)>, String> {
    let monitors = all_monitors()?;
    #[cfg(target_os = "macos")]
    if !using_e2e_fixture() && crate::screencapturekit::screenshot_available() {
        let infos: Vec<MonitorInfo> = monitors
            .iter()
            .enumerate()
            .map(|(index, monitor)| monitor_info(index, monitor))
            .collect::<Result<_, _>>()?;
        let specs: Option<Vec<(u32, f64)>> = monitors
            .iter()
            .zip(&infos)
            .map(|(monitor, info)| monitor.id().ok().map(|id| (id, info.scale_factor)))
            .collect();
        if let Some(specs) = specs {
            match crate::screencapturekit::capture_displays(&specs) {
                Ok(images) => {
                    return monitors
                        .iter()
                        .zip(infos)
                        .zip(images)
                        .map(|((monitor, info), captured)| {
                            let image = match captured {
                                Ok(image) => image,
                                Err(err) => {
                                    eprintln!(
                                        "Grab-it: capturing display {} without ScreenCaptureKit: {err}",
                                        info.index + 1
                                    );
                                    monitor_image(monitor, "could not capture the screen")?
                                }
                            };
                            Ok((info, image))
                        })
                        .collect();
                }
                Err(err) => {
                    eprintln!("Grab-it: capturing screens without ScreenCaptureKit: {err}");
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    if !using_e2e_fixture()
        && crate::x11_shm::should_use()
        && let Ok(output_ids) = monitors
            .iter()
            .map(Monitor::id)
            .collect::<Result<Vec<_>, _>>()
        && let Ok(images) = crate::x11_shm::capture_outputs(&output_ids)
    {
        return monitors
            .iter()
            .enumerate()
            .zip(images)
            .map(|((index, monitor), image)| Ok((monitor_info(index, monitor)?, image)))
            .collect();
    }
    monitors
        .iter()
        .enumerate()
        .map(|(index, monitor)| {
            let image = monitor_image(monitor, "could not capture the screen")?;
            Ok((monitor_info(index, monitor)?, image))
        })
        .collect()
}

pub fn capture_all_with_monitors() -> Result<(RgbaImage, Vec<MonitorInfo>), String> {
    let frames = capture_monitors()?;
    let tiles: Vec<Tile<'_>> = frames
        .iter()
        .map(|(info, image)| Tile {
            x: info.x,
            y: info.y,
            width: info.width,
            height: info.height,
            image,
        })
        .collect();
    let image = stitch(&tiles).ok_or_else(|| "no monitors found".to_owned())?;
    let monitors = frames.into_iter().map(|(info, _)| info).collect();
    Ok((image, monitors))
}

pub fn capture_all() -> Result<RgbaImage, String> {
    capture_all_with_monitors().map(|(image, _)| image)
}

pub fn capture_monitor_with_info(index: usize) -> Result<(RgbaImage, MonitorInfo), String> {
    let monitors = all_monitors()?;
    let monitor = monitors
        .get(index)
        .ok_or_else(|| format!("monitor {} is no longer connected", index + 1))?;
    let info = monitor_info(index, monitor)?;
    let image = one_monitor_image(monitor, info.scale_factor)?;
    Ok((image, info))
}

pub fn capture_monitor(index: usize) -> Result<RgbaImage, String> {
    capture_monitor_with_info(index).map(|(image, _)| image)
}

#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn one_monitor_image(monitor: &Monitor, scale_factor: f64) -> Result<RgbaImage, String> {
    #[cfg(target_os = "macos")]
    if !using_e2e_fixture()
        && crate::screencapturekit::screenshot_available()
        && let Ok(display_id) = monitor.id()
    {
        match crate::screencapturekit::capture_display(display_id, scale_factor) {
            Ok(image) => return Ok(image),
            Err(err) => {
                eprintln!("Grab-it: capturing monitor without ScreenCaptureKit: {err}");
            }
        }
    }
    monitor_image(monitor, "could not capture the monitor")
}

pub fn capture_window(id: u32) -> Result<RgbaImage, String> {
    #[cfg(target_os = "macos")]
    if !using_e2e_fixture() && crate::screencapturekit::screenshot_available() {
        match crate::screencapturekit::capture_window(id) {
            Ok(image) => return Ok(image),
            Err(err) => {
                eprintln!("Grab-it: capturing window without ScreenCaptureKit: {err}");
            }
        }
    }
    #[cfg(target_os = "linux")]
    if !using_e2e_fixture()
        && let Some(windows) = native::Windows::open()
        && let Ok(image) = windows.image(id)
    {
        return Ok(image);
    }
    let windows = Window::all().map_err(|e| err("could not list windows", e))?;
    let window = windows
        .into_iter()
        .find(|window| window.id().ok() == Some(id))
        .ok_or_else(|| "the window was closed".to_string())?;
    let image = window_image(&window, "could not capture the window")?;
    #[cfg(target_os = "windows")]
    if let Some((whole, frame)) = native::bounds(id) {
        return Ok(only_the_frame(image, whole, frame));
    }
    Ok(image)
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn only_the_frame(image: RgbaImage, whole: Rect, frame: Rect) -> RgbaImage {
    let scale = |pixels: u32, size: u32| f64::from(pixels) / f64::from(size.max(1));
    let (sx, sy) = (
        scale(image.width(), whole.width),
        scale(image.height(), whole.height),
    );
    let part = Rect {
        x: (f64::from(frame.x - whole.x) * sx).round() as i32,
        y: (f64::from(frame.y - whole.y) * sy).round() as i32,
        width: (f64::from(frame.width) * sx).round() as u32,
        height: (f64::from(frame.height) * sy).round() as u32,
    };
    crate::capture::crop(&image, part).unwrap_or(image)
}

#[cfg(any(feature = "e2e", test))]
mod fixture {
    use std::path::Path;

    use image::{RgbaImage, imageops::FilterType};

    pub const CAPTURE_VAR: &str = "GRAB_IT_E2E_CAPTURE";

    #[cfg(all(feature = "e2e", any(target_os = "macos", target_os = "linux")))]
    pub fn active() -> bool {
        std::env::var_os(CAPTURE_VAR).is_some_and(|path| !path.is_empty())
    }

    #[cfg(feature = "e2e")]
    pub fn stand_in(
        size: impl FnOnce() -> Result<(u32, u32), String>,
    ) -> Option<Result<RgbaImage, String>> {
        let path = std::env::var_os(CAPTURE_VAR).filter(|path| !path.is_empty())?;
        Some(size().and_then(|(width, height)| load(Path::new(&path), width, height)))
    }

    pub fn load(path: &Path, width: u32, height: u32) -> Result<RgbaImage, String> {
        if width == 0 || height == 0 {
            return Err(format!(
                "{CAPTURE_VAR}: nothing to capture at {width}×{height}"
            ));
        }
        let image = image::open(path)
            .map_err(|e| format!("{CAPTURE_VAR}: could not read {}: {e}", path.display()))?
            .to_rgba8();
        if image.dimensions() == (width, height) {
            return Ok(image);
        }
        Ok(image::imageops::resize(
            &image,
            width,
            height,
            FilterType::Triangle,
        ))
    }
}

pub fn monitor_at(monitors: &[MonitorInfo], x: f64, y: f64) -> Option<&MonitorInfo> {
    monitors.iter().find(|monitor| {
        contains(
            &Rect {
                x: monitor.x,
                y: monitor.y,
                width: monitor.width,
                height: monitor.height,
            },
            x,
            y,
        )
    })
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Own,
    Popup,
    Window(WindowInfo),
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    Shell(Shell),
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Taskbar,
    TrayOverflow,
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn shell_of_class(class: &str) -> Option<Shell> {
    match class {
        "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" => Some(Shell::Taskbar),
        "NotifyIconOverflowWindow" | "TopLevelWindowForOverflowXamlIsland" => {
            Some(Shell::TrayOverflow)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HitWindow {
    pub info: WindowInfo,
    pub own: bool,
    pub popup: bool,
}

pub fn classify(windows: &[HitWindow], x: f64, y: f64) -> Hit {
    match windows
        .iter()
        .find(|window| contains(&window.info.rect, x, y))
    {
        None => Hit::Nothing,
        Some(window) if window.own => Hit::Own,
        Some(window) if window.popup => Hit::Popup,
        Some(window) => Hit::Window(window.info.clone()),
    }
}

pub fn hit_test(x: f64, y: f64) -> Hit {
    let own_pid = std::process::id();
    #[cfg(target_os = "macos")]
    {
        let windows: Vec<HitWindow> = mac::list()
            .into_iter()
            .filter(|window| window.alpha > 0.0 && window.rect.width > 0 && window.rect.height > 0)
            .map(|window| HitWindow {
                own: window.pid == own_pid,
                popup: window.layer != 0,
                info: WindowInfo {
                    id: window.id,
                    app_name: window.app_name,
                    title: window.title,
                    rect: window.rect,
                },
            })
            .collect();
        classify(&windows, x, y)
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(hit) = native::popup_at(x, y, own_pid) {
            return hit;
        }
        let Ok(all) = Window::all() else {
            return Hit::Nothing;
        };
        let windows: Vec<HitWindow> = shown_windows(&all)
            .into_iter()
            .map(|(pid, info)| HitWindow {
                own: pid == Some(own_pid),
                popup: false,
                info,
            })
            .collect();
        classify(&windows, x, y)
    }
}

#[cfg(target_os = "windows")]
mod native {
    use windows::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetWindowRect, GetWindowThreadProcessId, WindowFromPoint,
        },
    };

    use super::{Hit, shell_of_class};
    use crate::capture::Rect;

    pub struct Windows;

    impl Windows {
        pub fn open() -> Option<Self> {
            Some(Self)
        }

        pub fn shown(&self, _id: u32) -> bool {
            true
        }

        pub fn rect(&self, id: u32) -> Option<Rect> {
            bounds(id).map(|(_, frame)| frame)
        }
    }

    pub fn bounds(id: u32) -> Option<(Rect, Rect)> {
        let window = HWND(id as i32 as isize as *mut std::ffi::c_void);
        let mut whole = RECT::default();
        unsafe { GetWindowRect(window, &raw mut whole) }.ok()?;
        let mut frame = RECT::default();
        let read = unsafe {
            DwmGetWindowAttribute(
                window,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&raw mut frame).cast(),
                size_of::<RECT>() as u32,
            )
        };
        let whole = rect_of(whole)?;
        let frame = read.ok().and_then(|()| rect_of(frame)).unwrap_or(whole);
        Some((whole, frame))
    }

    fn rect_of(rect: RECT) -> Option<Rect> {
        let width = u32::try_from(rect.right - rect.left).ok()?;
        let height = u32::try_from(rect.bottom - rect.top).ok()?;
        (width > 0 && height > 0).then_some(Rect {
            x: rect.left,
            y: rect.top,
            width,
            height,
        })
    }

    pub fn popup_at(x: f64, y: f64, own_pid: u32) -> Option<Hit> {
        let point = POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        };
        unsafe {
            let window = WindowFromPoint(point);
            if window.0.is_null() {
                return None;
            }
            let root = GetAncestor(window, GA_ROOT);
            let root = if root.0.is_null() { window } else { root };
            let mut pid = 0u32;
            GetWindowThreadProcessId(root, Some(&mut pid as *mut u32));
            if pid == own_pid {
                return Some(Hit::Own);
            }
            let mut class = [0u16; 64];
            let len = windows::Win32::UI::WindowsAndMessaging::GetClassNameW(root, &mut class);
            let class = String::from_utf16_lossy(&class[..len.max(0) as usize]);
            if class == "#32768" {
                return Some(Hit::Popup);
            }
            shell_of_class(&class).map(Hit::Shell)
        }
    }
}

#[cfg(target_os = "linux")]
mod native {
    use x11rb::{
        connection::Connection as _,
        protocol::xproto::{AtomEnum, ConnectionExt as _},
    };

    use super::Hit;
    pub use crate::x11_windows::Windows;

    pub fn popup_at(_x: f64, _y: f64, own_pid: u32) -> Option<Hit> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let child = conn.query_pointer(root).ok()?.reply().ok()?.child;
        if child == x11rb::NONE {
            return None;
        }
        let attributes = conn.get_window_attributes(child).ok()?.reply().ok()?;
        if !attributes.override_redirect {
            return None;
        }
        let atom = conn
            .intern_atom(false, b"_NET_WM_PID")
            .ok()?
            .reply()
            .ok()?
            .atom;
        let pid = conn
            .get_property(false, child, atom, AtomEnum::CARDINAL, 0, 1)
            .ok()?
            .reply()
            .ok()
            .and_then(|reply| reply.value32().and_then(|mut values| values.next()));
        Some(if pid == Some(own_pid) {
            Hit::Own
        } else {
            Hit::Popup
        })
    }
}

fn contains(rect: &Rect, x: f64, y: f64) -> bool {
    let (left, top) = (f64::from(rect.x), f64::from(rect.y));
    x >= left && y >= top && x < left + f64::from(rect.width) && y < top + f64::from(rect.height)
}

#[derive(Debug, Default)]
pub struct Desktop {
    pub foreground: Foreground,
    pub windows: Vec<WindowInfo>,
    pub active_app: Option<u32>,
}

pub fn desktop() -> Desktop {
    #[cfg(target_os = "macos")]
    {
        let listed = mac::list();
        let active = mac::active_pid();
        let own_pid = std::process::id();
        Desktop {
            foreground: front_of(&listed, active),
            windows: pickable(listed, own_pid),
            active_app: active.filter(|pid| *pid != own_pid),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let own_pid = std::process::id();
        let Ok(all) = Window::all() else {
            return Desktop {
                foreground: Foreground::default(),
                windows: Vec::new(),
                active_app: None,
            };
        };
        Desktop {
            foreground: foreground_from(&all, own_pid),
            windows: windows_from(&all, own_pid),
            active_app: None,
        }
    }
}

fn own_is_ordinary(title: &str) -> bool {
    title == "Grab-it" || title.contains(" - Grab-it ")
}

#[cfg(not(target_os = "macos"))]
fn windows_from(all: &[Window], own_pid: u32) -> Vec<WindowInfo> {
    shown_windows(all)
        .into_iter()
        .filter(|(pid, info)| *pid != Some(own_pid) || own_is_ordinary(&info.title))
        .map(|(_, info)| info)
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn shown_windows(all: &[Window]) -> Vec<(Option<u32>, WindowInfo)> {
    let native = native::Windows::open();
    let mut windows: Vec<(i32, Option<u32>, WindowInfo)> = all
        .iter()
        .filter(|window| !window.is_minimized().unwrap_or(false))
        .filter_map(|window| {
            let id = window.id().ok()?;
            if native.as_ref().is_some_and(|native| !native.shown(id)) {
                return None;
            }
            let rect = match native.as_ref().and_then(|native| native.rect(id)) {
                Some(rect) => rect,
                None => Rect {
                    x: window.x().ok()?,
                    y: window.y().ok()?,
                    width: window.width().ok()?,
                    height: window.height().ok()?,
                },
            };
            if rect.width == 0 || rect.height == 0 {
                return None;
            }
            let info = WindowInfo {
                id,
                app_name: window.app_name().unwrap_or_default(),
                title: window.title().unwrap_or_default(),
                rect,
            };
            Some((window.z().unwrap_or(0), window.pid().ok(), info))
        })
        .collect();
    windows.sort_by_key(|(z, _, _)| std::cmp::Reverse(*z));
    windows
        .into_iter()
        .map(|(_, pid, info)| (pid, info))
        .collect()
}

#[cfg(not(target_os = "macos"))]
fn foreground_from(all: &[Window], own_pid: u32) -> Foreground {
    let focused = all
        .iter()
        .find(|window| window.is_focused().unwrap_or(false) && window.pid().ok() != Some(own_pid));
    let non_empty = |text: String| (!text.is_empty()).then_some(text);
    match focused {
        Some(window) => Foreground {
            app: window.app_name().ok().and_then(non_empty),
            window_title: window.title().ok().and_then(non_empty),
        },
        None => Foreground::default(),
    }
}

pub fn foreground() -> Foreground {
    #[cfg(target_os = "macos")]
    {
        front_of(&mac::list(), mac::active_pid())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let Ok(all) = Window::all() else {
            return Foreground::default();
        };
        foreground_from(&all, std::process::id())
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct ListedWindow {
    id: u32,
    pid: u32,
    layer: i32,
    alpha: f64,
    app_name: String,
    title: String,
    rect: Rect,
    is_app: bool,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn pickable(listed: Vec<ListedWindow>, own_pid: u32) -> Vec<WindowInfo> {
    listed
        .into_iter()
        .filter(|window| {
            window.layer == 0
                && window.alpha > 0.0
                && (window.pid != own_pid || own_is_ordinary(&window.title))
                && window.is_app
                && window.rect.width > 0
                && window.rect.height > 0
        })
        .map(|window| WindowInfo {
            id: window.id,
            app_name: window.app_name,
            title: window.title,
            rect: window.rect,
        })
        .collect()
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn front_of(listed: &[ListedWindow], active_pid: Option<u32>) -> Foreground {
    let Some(pid) = active_pid else {
        return Foreground::default();
    };
    let own = listed.iter().filter(|window| window.pid == pid);
    let front = own
        .clone()
        .find(|window| window.layer == 0)
        .or_else(|| own.clone().next());
    let non_empty = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    match front {
        Some(window) => Foreground {
            app: non_empty(&window.app_name),
            window_title: non_empty(&window.title),
        },
        None => Foreground::default(),
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::collections::HashMap;
    use std::ffi::c_void;

    use objc2_app_kit::{NSRunningApplication, NSWorkspace};
    use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CFString, CGRect};
    use objc2_core_graphics::{
        CGRectMakeWithDictionaryRepresentation, CGWindowListCopyWindowInfo, CGWindowListOption,
    };
    use objc2_foundation::{NSNumber, NSString};

    use super::ListedWindow;
    use crate::capture::Rect;

    fn value(dictionary: &CFDictionary, key: &CFString) -> *const c_void {
        let key_ref = key as *const CFString;
        unsafe { dictionary.value(key_ref.cast()) }
    }

    fn number<T: Default>(
        dictionary: &CFDictionary,
        key: &CFString,
        kind: CFNumberType,
    ) -> Option<T> {
        let number = value(dictionary, key) as *const CFNumber;
        if number.is_null() {
            return None;
        }
        let mut out = T::default();
        let read = unsafe { (*number).value(kind, (&mut out as *mut T).cast()) };
        read.then_some(out)
    }

    fn int(dictionary: &CFDictionary, key: &CFString) -> Option<i32> {
        number(dictionary, key, CFNumberType::IntType)
    }

    fn string(dictionary: &CFDictionary, key: &CFString) -> String {
        let string = value(dictionary, key) as *const CFString;
        if string.is_null() {
            return String::new();
        }
        unsafe { (*string).to_string() }
    }

    fn bounds(dictionary: &CFDictionary, key: &CFString) -> Option<CGRect> {
        let bounds = value(dictionary, key) as *const CFDictionary;
        if bounds.is_null() {
            return None;
        }
        let mut rect = CGRect::default();
        let read = unsafe { CGRectMakeWithDictionaryRepresentation(Some(&*bounds), &mut rect) };
        read.then_some(rect)
    }

    pub(super) fn list() -> Vec<ListedWindow> {
        let Some(windows) = CGWindowListCopyWindowInfo(
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
            0,
        ) else {
            return Vec::new();
        };
        let key_sharing = CFString::from_str("kCGWindowSharingState");
        let key_number = CFString::from_str("kCGWindowNumber");
        let key_bounds = CFString::from_str("kCGWindowBounds");
        let key_owner = CFString::from_str("kCGWindowOwnerName");
        let key_name = CFString::from_str("kCGWindowName");
        let key_pid = CFString::from_str("kCGWindowOwnerPID");
        let key_layer = CFString::from_str("kCGWindowLayer");
        let key_alpha = CFString::from_str("kCGWindowAlpha");

        let count = windows.count();
        let mut listed = Vec::with_capacity(count as usize);
        let mut apps: HashMap<i32, bool> = HashMap::new();
        for i in 0..count {
            let dictionary = unsafe { windows.value_at_index(i) } as *const CFDictionary;
            if dictionary.is_null() {
                continue;
            }
            let dictionary = unsafe { &*dictionary };
            if int(dictionary, &key_sharing) == Some(0) {
                continue;
            }
            let (Some(id), Some(rect)) = (
                int(dictionary, &key_number),
                bounds(dictionary, &key_bounds),
            ) else {
                continue;
            };
            let app_name = string(dictionary, &key_owner);
            let title = string(dictionary, &key_name);
            if title == "StatusIndicator" && app_name == "Window Server" {
                continue;
            }
            let pid = int(dictionary, &key_pid).unwrap_or(-1);
            let is_app = pid >= 0
                && *apps.entry(pid).or_insert_with(|| {
                    NSRunningApplication::runningApplicationWithProcessIdentifier(pid).is_some()
                });
            listed.push(ListedWindow {
                id: id as u32,
                pid: pid as u32,
                layer: int(dictionary, &key_layer).unwrap_or(0),
                alpha: number(dictionary, &key_alpha, CFNumberType::DoubleType).unwrap_or(1.0),
                app_name,
                title,
                rect: Rect {
                    x: rect.origin.x as i32,
                    y: rect.origin.y as i32,
                    width: rect.size.width as u32,
                    height: rect.size.height as u32,
                },
                is_app,
            });
        }
        listed
    }

    #[allow(deprecated, unused_unsafe)]
    pub(super) fn active_pid() -> Option<u32> {
        let pid_key = NSString::from_str("NSApplicationProcessIdentifier");
        unsafe {
            NSWorkspace::sharedWorkspace()
                .activeApplication()
                .and_then(|dictionary| dictionary.valueForKey(&pid_key))
                .and_then(|pid| pid.downcast::<NSNumber>().ok())
                .map(|pid| pid.intValue() as u32)
        }
    }
}

pub fn foreground_of(window: &WindowInfo) -> Foreground {
    let non_empty = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    Foreground {
        app: non_empty(&window.app_name),
        window_title: non_empty(&window.title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_e2e_fixture_is_resized_to_the_reported_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fixture.png");
        RgbaImage::from_pixel(4, 2, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();

        let same = fixture::load(&path, 4, 2).unwrap();
        assert_eq!(same.dimensions(), (4, 2));
        let resized = fixture::load(&path, 8, 6).unwrap();
        assert_eq!(resized.dimensions(), (8, 6));
        assert_eq!(resized.get_pixel(7, 5), &image::Rgba([10, 20, 30, 255]));
        assert!(fixture::load(&path, 0, 6).is_err());
        assert!(fixture::load(&dir.path().join("missing.png"), 8, 6).is_err());
    }

    #[test]
    fn the_invisible_border_is_cut_off_a_window_image() {
        let whole = Rect {
            x: 93,
            y: 100,
            width: 214,
            height: 107,
        };
        let frame = Rect {
            x: 100,
            y: 100,
            width: 200,
            height: 100,
        };
        let mut image = RgbaImage::from_pixel(214, 107, image::Rgba([0, 0, 0, 255]));
        image.put_pixel(7, 0, image::Rgba([9, 9, 9, 255]));
        let cut = only_the_frame(image, whole, frame);
        assert_eq!(cut.dimensions(), (200, 100));
        assert_eq!(cut.get_pixel(0, 0).0, [9, 9, 9, 255]);

        let twice = only_the_frame(RgbaImage::new(428, 214), whole, frame);
        assert_eq!(twice.dimensions(), (400, 200));
        let exact = only_the_frame(RgbaImage::new(200, 100), frame, frame);
        assert_eq!(exact.dimensions(), (200, 100));
    }

    fn window(id: u32, x: i32, y: i32, width: u32, height: u32) -> WindowInfo {
        WindowInfo {
            id,
            app_name: format!("App {id}"),
            title: String::new(),
            rect: Rect {
                x,
                y,
                width,
                height,
            },
        }
    }

    #[test]
    fn the_front_window_under_the_point_is_found() {
        let ordinary = |info: WindowInfo| HitWindow {
            info,
            own: false,
            popup: false,
        };
        let windows = [
            ordinary(window(1, 100, 100, 200, 100)),
            ordinary(window(2, 0, 0, 800, 600)),
        ];
        let id = |x, y| match classify(&windows, x, y) {
            Hit::Window(window) => Some(window.id),
            _ => None,
        };
        assert_eq!(id(150.0, 150.0), Some(1));
        assert_eq!(id(50.5, 20.0), Some(2));
        assert_eq!(id(800.0, 10.0), None);
        assert_eq!(id(-1.0, 10.0), None);
    }

    #[test]
    fn a_popup_over_a_large_window_is_told_apart() {
        let hit = |info: WindowInfo, own: bool, popup: bool| HitWindow { info, own, popup };
        let windows = [
            hit(window(9, 900, 0, 200, 200), true, false),
            hit(window(3, 100, 100, 180, 240), false, true),
            hit(window(2, 0, 0, 1600, 1000), false, false),
        ];
        assert_eq!(classify(&windows, 150.0, 150.0), Hit::Popup);
        assert_eq!(
            classify(&windows, 50.0, 50.0),
            Hit::Window(window(2, 0, 0, 1600, 1000))
        );
        assert_eq!(classify(&windows, 950.0, 50.0), Hit::Own);
        assert_eq!(classify(&windows, 5000.0, 50.0), Hit::Nothing);
    }

    #[test]
    fn the_taskbar_and_the_tray_overflow_are_told_apart() {
        assert_eq!(shell_of_class("Shell_TrayWnd"), Some(Shell::Taskbar));
        assert_eq!(
            shell_of_class("Shell_SecondaryTrayWnd"),
            Some(Shell::Taskbar)
        );
        assert_eq!(
            shell_of_class("NotifyIconOverflowWindow"),
            Some(Shell::TrayOverflow)
        );
        assert_eq!(
            shell_of_class("TopLevelWindowForOverflowXamlIsland"),
            Some(Shell::TrayOverflow)
        );
        assert_eq!(shell_of_class("Notepad"), None);
        assert_eq!(shell_of_class("#32768"), None);
    }

    #[test]
    fn the_monitor_under_the_point_is_found() {
        let monitor = |index: usize, x: i32| MonitorInfo {
            index,
            name: String::new(),
            x,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: index == 0,
        };
        let monitors = [monitor(0, 0), monitor(1, -1920)];
        assert_eq!(monitor_at(&monitors, -10.0, 5.0).map(|m| m.index), Some(1));
        assert_eq!(monitor_at(&monitors, 10.0, 5.0).map(|m| m.index), Some(0));
        assert!(monitor_at(&monitors, 10.0, 2000.0).is_none());
    }

    fn listed(id: u32, pid: u32, layer: i32, app_name: &str) -> ListedWindow {
        ListedWindow {
            id,
            pid,
            layer,
            alpha: 1.0,
            app_name: app_name.into(),
            title: format!("window {id}"),
            rect: Rect {
                x: 0,
                y: 0,
                width: 800,
                height: 600,
            },
            is_app: true,
        }
    }

    #[test]
    fn grab_its_library_editors_and_guide_are_ordinary_windows() {
        for title in [
            "Grab-it",
            "2026-12-31 13-44-52.png - Grab-it Editor",
            "Grab-it plan.png - Grab-it Editor",
            "clip.mp4 - Grab-it Recording Editor",
            "Steps - Grab-it Guide",
        ] {
            assert!(own_is_ordinary(title), "{title}");
        }
        for title in ["", "Grab-it capture", "Grab-it pin", "Grab-it Quick Access"] {
            assert!(!own_is_ordinary(title), "{title}");
        }
    }

    #[test]
    fn only_ordinary_visible_windows_are_pickable() {
        let mut clear = listed(4, 20, 0, "Ghost");
        clear.alpha = 0.0;
        let mut empty = listed(5, 20, 0, "Empty");
        empty.rect.width = 0;
        let mut border = listed(8, 60, 0, "borders");
        border.title = String::new();
        border.is_app = false;
        let mut library = listed(9, 10, 0, "Grab-it");
        library.title = "Grab-it".into();
        let windows = [
            border,
            listed(1, 30, 25, "Control Center"),
            listed(2, 10, 0, "Grab-it"),
            library,
            listed(3, 20, 0, "Safari"),
            clear,
            empty,
            listed(6, 40, 20, "Dock"),
            listed(7, 50, 0, "Finder"),
        ];
        let ids: Vec<u32> = pickable(windows.to_vec(), 10)
            .iter()
            .map(|w| w.id)
            .collect();
        assert_eq!(ids, vec![9, 3, 7]);
    }

    #[test]
    fn the_foreground_is_the_active_apps_front_ordinary_window() {
        let windows = [
            listed(1, 20, 3, "Safari"),
            listed(2, 30, 0, "Notes"),
            listed(3, 20, 0, "Safari"),
        ];
        assert_eq!(
            front_of(&windows, Some(20)),
            Foreground {
                app: Some("Safari".into()),
                window_title: Some("window 3".into()),
            }
        );
        assert_eq!(
            front_of(&windows[..1], Some(20)).window_title.as_deref(),
            Some("window 1")
        );
    }

    #[test]
    fn no_foreground_without_an_active_app_on_screen() {
        let windows = [listed(1, 20, 0, "Safari")];
        assert_eq!(front_of(&windows, None), Foreground::default());
        assert_eq!(front_of(&windows, Some(99)), Foreground::default());
    }
}
