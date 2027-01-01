use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::rt::AppHandle;
use crate::windows::E2eBrowserArgs;
use crate::{capture::Rect, compositor::Strip, screen::MonitorInfo, settings::RecordingSource};

pub const LABEL: &str = "record-frame";
const MARGIN: f64 = 6.0;
const BRACKET: i32 = 3;
const BRACKET_LENGTH: i32 = 16;
const NUMBER_ACROSS: i32 = 160;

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

fn page_url(shape: Shape, margin: f64, protected: bool, see_through: bool) -> String {
    format!(
        "index.html#/recordframe?shape={}&margin={}&protected={}{}",
        shape.as_str(),
        margin,
        if protected { 1 } else { 0 },
        if see_through { "" } else { "&solid=1" }
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
struct Outline {
    shape: Shape,
    size: (i32, i32),
    margin: i32,
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
impl Outline {
    fn strips(self, number: bool) -> Vec<Strip> {
        let mut strips = Vec::new();
        if self.shape != Shape::Screen {
            strips.extend(self.edge());
        }
        if self.shape != Shape::Screen || number {
            strips.extend(self.brackets());
        }
        if number {
            strips.extend(self.disc());
        }
        strips
    }

    fn edge(self) -> [Strip; 4] {
        let (width, height) = self.size;
        let at = self.margin - 1;
        let (across, down) = (width - 2 * at, height - 2 * at);
        [
            (at, at, across, 1),
            (at, height - at - 1, across, 1),
            (at, at, 1, down),
            (width - at - 1, at, 1, down),
        ]
    }

    fn brackets(self) -> [Strip; 8] {
        let (width, height) = self.size;
        let at = (self.margin - BRACKET).max(0);
        let (right, bottom) = (width - at, height - at);
        [
            (at, at, BRACKET_LENGTH, BRACKET),
            (at, at, BRACKET, BRACKET_LENGTH),
            (right - BRACKET_LENGTH, at, BRACKET_LENGTH, BRACKET),
            (right - BRACKET, at, BRACKET, BRACKET_LENGTH),
            (at, bottom - BRACKET, BRACKET_LENGTH, BRACKET),
            (at, bottom - BRACKET_LENGTH, BRACKET, BRACKET_LENGTH),
            (
                right - BRACKET_LENGTH,
                bottom - BRACKET,
                BRACKET_LENGTH,
                BRACKET,
            ),
            (
                right - BRACKET,
                bottom - BRACKET_LENGTH,
                BRACKET,
                BRACKET_LENGTH,
            ),
        ]
    }

    fn disc(self) -> Vec<Strip> {
        let (width, height) = self.size;
        let across = (width.min(height) * 2 / 5).min(NUMBER_ACROSS);
        let radius = f64::from(across) / 2.0;
        let (left, top) = ((width - across) / 2, (height - across) / 2);
        (0..across)
            .map(|row| {
                let from_middle = f64::from(row) + 0.5 - radius;
                let half = (radius * radius - from_middle * from_middle)
                    .max(0.0)
                    .sqrt();
                let inset = (radius - half).ceil() as i32;
                (left + inset, top + row, across - 2 * inset, 1)
            })
            .filter(|(_, _, width, _)| *width > 0)
            .collect()
    }
}

#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy)]
struct CutOut {
    outline: Outline,
    number: bool,
    loaded: bool,
    see_through: bool,
}

#[cfg(target_os = "linux")]
impl CutOut {
    fn strips(self) -> Option<Vec<Strip>> {
        if self.see_through && self.number {
            None
        } else if self.loaded {
            Some(self.outline.strips(self.number))
        } else {
            Some(Vec::new())
        }
    }
}

#[cfg(target_os = "linux")]
static CUT_OUT: std::sync::Mutex<Option<CutOut>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
fn cut_out(app: &AppHandle, change: impl FnOnce(&mut CutOut)) {
    let handle = app.clone();
    {
        let mut current = CUT_OUT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(cut_out) = current.as_mut() else {
            return;
        };
        change(cut_out);
    }
    if let Err(err) = app.run_on_main_thread(move || shape_window(&handle)) {
        eprintln!("Grab-it: could not shape the recorded area's outline: {err}");
    }
}

#[cfg(target_os = "linux")]
fn shape_window(app: &AppHandle) {
    let cut_out = *CUT_OUT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (Some(cut_out), Some(window)) = (cut_out, app.get_webview_window(LABEL)) else {
        return;
    };
    match cut_out.strips() {
        Some(strips) => crate::compositor::cut(&window, &strips),
        None => crate::compositor::uncut(&window),
    }
}

pub fn hide_number(app: &AppHandle) {
    #[cfg(target_os = "linux")]
    cut_out(app, |cut_out| cut_out.number = false);
    #[cfg(not(target_os = "linux"))]
    let _ = app;
}

pub fn show(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    shape: Shape,
    number: bool,
) {
    if let Some(window) = app.get_webview_window(LABEL) {
        #[cfg(target_os = "linux")]
        cut_out(app, |cut_out| cut_out.number = number);
        let _ = crate::windows::show_without_focus(&window);
        return;
    }
    if let Err(err) = create(app, monitor, image_size, rect, shape, number) {
        eprintln!("Grab-it: could not show the recorded area's outline: {err}");
    }
}

fn create(
    app: &AppHandle,
    monitor: &MonitorInfo,
    image_size: (u32, u32),
    rect: Rect,
    shape: Shape,
    number: bool,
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
    let see_through = crate::compositor::is_running();
    let url = page_url(shape, f64::from(margin) / scale, protected, see_through);
    #[cfg(target_os = "linux")]
    {
        *CUT_OUT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(CutOut {
            outline: Outline {
                shape,
                size: (
                    (f64::from(frame_size.0) / scale).round() as i32,
                    (f64::from(frame_size.1) / scale).round() as i32,
                ),
                margin: (f64::from(margin) / scale).round() as i32,
            },
            number,
            loaded: false,
            see_through,
        });
    }
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()))
        .e2e_browser_args()
        .title("Grab-it recorded area")
        .inner_size(
            f64::from(frame_size.0) / scale,
            f64::from(frame_size.1) / scale,
        )
        .decorations(false)
        .transparent(true)
        .resizable(cfg!(target_os = "linux"))
        .min_inner_size(1.0, 1.0)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible_on_all_workspaces(true)
        .content_protected(true)
        .focused(false)
        .shadow(false)
        .visible(false)
        .on_page_load(|window, payload| {
            #[cfg(target_os = "linux")]
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                cut_out(window.app_handle(), |cut_out| cut_out.loaded = true);
                let _ = window.set_ignore_cursor_events(true);
            }
            #[cfg(not(target_os = "linux"))]
            let _ = (window, payload);
        })
        .build()?;
    crate::overlay::place_window(
        &window,
        PhysicalPosition::new(position.0, position.1),
        PhysicalSize::new(frame_size.0, frame_size.1),
        scale,
    )?;
    #[cfg(target_os = "linux")]
    cut_out(app, |cut_out| cut_out.number = number);
    #[cfg(not(target_os = "linux"))]
    let _ = number;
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

    fn covered(strips: &[Strip], x: i32, y: i32) -> bool {
        strips.iter().any(|&(left, top, width, height)| {
            (left..left + width).contains(&x) && (top..top + height).contains(&y)
        })
    }

    #[test]
    fn without_a_compositor_only_the_outline_and_the_number_are_covered() {
        let outline = Outline {
            shape: Shape::Region,
            size: (412, 312),
            margin: 6,
        };
        let counting = outline.strips(true);
        let recording = outline.strips(false);
        for strips in [&counting, &recording] {
            for (x, y) in [(5, 5), (200, 5), (406, 306), (3, 3), (18, 4), (408, 295)] {
                assert!(covered(strips, x, y), "{x},{y}");
            }
            for (x, y) in [(0, 0), (6, 60), (30, 30), (405, 150)] {
                assert!(!covered(strips, x, y), "{x},{y}");
            }
        }
        assert!(covered(&counting, 206, 156));
        assert!(!covered(&counting, 206 - 60, 156 - 60));
        assert!(!covered(&recording, 206, 156));
        let recorded = |x: i32, y: i32| (6..406).contains(&x) && (6..306).contains(&y);
        for &(left, top, width, height) in &recording {
            assert!(!recorded(left, top) && !recorded(left + width - 1, top + height - 1));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_compositor_that_stops_leaves_the_recorded_area_uncovered() {
        let cut_out = |see_through, number| CutOut {
            outline: Outline {
                shape: Shape::Region,
                size: (412, 312),
                margin: 6,
            },
            number,
            loaded: true,
            see_through,
        };
        assert_eq!(cut_out(true, true).strips(), None);
        for see_through in [true, false] {
            let strips = cut_out(see_through, false).strips().unwrap();
            assert!(covered(&strips, 5, 5) && !covered(&strips, 206, 156));
        }
    }

    #[test]
    fn a_whole_display_is_covered_only_while_it_counts_down() {
        let outline = Outline {
            shape: Shape::Screen,
            size: (1920, 1080),
            margin: 0,
        };
        assert!(outline.strips(false).is_empty());
        let counting = outline.strips(true);
        assert!(covered(&counting, 0, 0) && covered(&counting, 1919, 1079));
        assert!(covered(&counting, 960, 540) && !covered(&counting, 960, 100));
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
            page_url(Shape::Window, 6.0, true, true),
            "index.html#/recordframe?shape=window&margin=6&protected=1"
        );
        assert_eq!(
            page_url(Shape::Screen, 0.0, false, false),
            "index.html#/recordframe?shape=screen&margin=0&protected=0&solid=1"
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
