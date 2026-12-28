use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::rt::AppHandle;
use crate::windows::E2eBrowserArgs;
use crate::{capture::Rect, screen::MonitorInfo, settings::RecordingSource};

pub const LABEL: &str = "record-frame";
const MARGIN: f64 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    Region,
    Window,
    Screen,
}

impl Shape {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Window => "window",
            Self::Screen => "screen",
        }
    }
}

pub fn shape_for(rect: Rect, image_size: (u32, u32), source: RecordingSource) -> Shape {
    let whole = rect.x <= 0
        && rect.y <= 0
        && i64::from(rect.x) + i64::from(rect.width) >= i64::from(image_size.0)
        && i64::from(rect.y) + i64::from(rect.height) >= i64::from(image_size.1);
    if whole {
        return Shape::Screen;
    }
    match source {
        RecordingSource::Window => Shape::Window,
        RecordingSource::Region | RecordingSource::Screen => Shape::Region,
    }
}

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

fn margin_px(shape: Shape, scale: f64) -> u32 {
    match shape {
        Shape::Screen => 0,
        Shape::Region | Shape::Window => (MARGIN * valid_scale(scale)).round() as u32,
    }
}

pub fn frame_around(origin: (i32, i32), size: (u32, u32), margin: u32) -> ((i32, i32), (u32, u32)) {
    (
        (origin.0 - margin as i32, origin.1 - margin as i32),
        (size.0 + 2 * margin, size.1 + 2 * margin),
    )
}

fn page_url(shape: Shape, margin: f64, protected: bool) -> String {
    format!(
        "index.html#/recordframe?shape={}&margin={}&protected={}",
        shape.as_str(),
        margin,
        if protected { 1 } else { 0 }
    )
}

pub fn show(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    shape: Shape,
) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = crate::windows::show_without_focus(&window);
        return;
    }
    if let Err(err) = create(app, monitor, image_size, rect, shape) {
        eprintln!("Grab-it: could not show the recorded area's outline: {err}");
    }
}

fn create(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    shape: Shape,
) -> tauri::Result<()> {
    let placements = app.available_monitors().unwrap_or_default();
    let (origin, size) = crate::overlay::placement_for(monitor, &placements);
    let (area_origin, area_size) = crate::webcam::screen_area(
        rect,
        image_size,
        (origin.x, origin.y),
        (size.width, size.height),
    );
    let scale = valid_scale(monitor.scale_factor);
    let margin = margin_px(shape, scale);
    let (position, frame_size) = frame_around(area_origin, area_size, margin);
    let protected = cfg!(any(target_os = "macos", target_os = "windows"));
    let url = page_url(shape, f64::from(margin) / scale, protected);
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()))
        .e2e_browser_args()
        .title("Grab-it recorded area")
        .inner_size(
            f64::from(frame_size.0) / scale,
            f64::from(frame_size.1) / scale,
        )
        .decorations(false)
        .transparent(true)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .content_protected(true)
        .focused(false)
        .shadow(false)
        .visible(false)
        .build()?;
    crate::overlay::place_window(
        &window,
        PhysicalPosition::new(position.0, position.1),
        PhysicalSize::new(frame_size.0, frame_size.1),
        scale,
    )?;
    #[cfg(target_os = "windows")]
    window.set_ignore_cursor_events(true)?;
    crate::windows::show_without_focus(&window)?;
    #[cfg(not(target_os = "windows"))]
    window.set_ignore_cursor_events(true)?;
    Ok(())
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL)
        && let Err(err) = window.destroy()
    {
        eprintln!("Grab-it: could not close the recorded area's outline: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_whole_display_is_a_screen_whatever_was_picked() {
        let size = (2560, 1440);
        let whole = rect(0, 0, 2560, 1440);
        assert_eq!(
            shape_for(whole, size, RecordingSource::Screen),
            Shape::Screen
        );
        assert_eq!(
            shape_for(whole, size, RecordingSource::Region),
            Shape::Screen
        );
        assert_eq!(
            shape_for(whole, size, RecordingSource::Window),
            Shape::Screen
        );
    }

    #[test]
    fn a_part_of_the_display_is_a_window_or_a_region() {
        let size = (2560, 1440);
        let part = rect(100, 80, 1280, 720);
        assert_eq!(
            shape_for(part, size, RecordingSource::Window),
            Shape::Window
        );
        assert_eq!(
            shape_for(part, size, RecordingSource::Region),
            Shape::Region
        );
        assert_eq!(
            shape_for(part, size, RecordingSource::Screen),
            Shape::Region
        );
        assert_eq!(
            shape_for(rect(0, 40, 2560, 1400), size, RecordingSource::Window),
            Shape::Window
        );
    }

    #[test]
    fn the_window_grows_by_the_margin_on_every_side() {
        assert_eq!(
            frame_around((100, 50), (1280, 720), 6),
            ((94, 44), (1292, 732))
        );
        assert_eq!(
            frame_around((0, 0), (1920, 1080), 0),
            ((0, 0), (1920, 1080))
        );
    }

    #[test]
    fn the_margin_grows_with_the_scale_and_is_none_round_a_display() {
        assert_eq!(margin_px(Shape::Region, 1.0), 6);
        assert_eq!(margin_px(Shape::Window, 2.0), 12);
        assert_eq!(margin_px(Shape::Region, f64::NAN), 6);
        assert_eq!(margin_px(Shape::Screen, 2.0), 0);
    }

    #[test]
    fn the_page_is_told_the_shape_margin_and_protection() {
        assert_eq!(
            page_url(Shape::Window, 6.0, true),
            "index.html#/recordframe?shape=window&margin=6&protected=1"
        );
        assert_eq!(
            page_url(Shape::Screen, 0.0, false),
            "index.html#/recordframe?shape=screen&margin=0&protected=0"
        );
    }

    #[test]
    fn the_frame_on_a_display_of_another_scale_is_placed_in_its_points() {
        let frame_on = |origin: (i32, i32), size: (u32, u32), region: Rect, scale: f64| {
            let (area_origin, area_size) = crate::webcam::screen_area(region, size, origin, size);
            let (position, frame_size) =
                frame_around(area_origin, area_size, margin_px(Shape::Region, scale));
            let (position, frame_size) = crate::overlay::logical_frame(
                PhysicalPosition::new(position.0, position.1),
                PhysicalSize::new(frame_size.0, frame_size.1),
                scale,
            );
            (
                (position.x, position.y),
                (frame_size.width, frame_size.height),
            )
        };
        assert_eq!(
            frame_on((640, -1080), (2560, 1080), rect(100, 50, 1280, 720), 1.0),
            ((734.0, -1036.0), (1292.0, 732.0))
        );
        assert_eq!(
            frame_on((6400, 0), (3840, 2160), rect(200, 100, 1000, 500), 2.0),
            ((3294.0, 44.0), (512.0, 262.0))
        );
    }
}
