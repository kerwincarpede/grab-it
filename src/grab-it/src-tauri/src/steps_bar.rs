use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder};

use crate::record_bar::{self, Display};
use crate::rt::AppHandle;
use crate::steps::StepsTally;
use crate::windows::E2eBrowserArgs;

pub const LABEL: &str = "steps-bar";
const SIZE: (f64, f64) = (296.0, 56.0);
pub const TAKEN_EVENT: &str = "steps-taken";

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

pub fn placement(display: &Display) -> ((i32, i32), (u32, u32)) {
    placement_of(SIZE, display)
}

pub(crate) fn placement_of(size: (f64, f64), display: &Display) -> ((i32, i32), (u32, u32)) {
    let scale = valid_scale(display.scale);
    let size = (
        (size.0 * scale).round() as u32,
        (size.1 * scale).round() as u32,
    );
    (record_bar::position_at(None, size, display), size)
}

pub(crate) fn pointer_display(app: &AppHandle) -> Option<Display> {
    let monitors = app.available_monitors().unwrap_or_default();
    let listed = crate::screen::monitors().unwrap_or_default();
    listed
        .iter()
        .find(|monitor| record_bar::pointer_on(app, monitor))
        .and_then(|monitor| record_bar::monitor_for(monitor, &monitors))
        .cloned()
        .or_else(|| app.primary_monitor().ok().flatten())
        .or_else(|| monitors.first().cloned())
        .map(|monitor| record_bar::display_of(&monitor))
}

pub fn show(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        return;
    }
    let Some(display) = pointer_display(app) else {
        eprintln!("Grab-it: no display to show the step capture pill on");
        return;
    };
    if let Err(err) = create(app, &display) {
        eprintln!("Grab-it: could not show the step capture pill: {err}");
    }
}

fn create(app: &AppHandle, display: &Display) -> tauri::Result<()> {
    open_pill(
        app,
        Pill {
            label: LABEL,
            route: "stepsbar".into(),
            title: "Grab-it step capture",
            size: SIZE,
        },
        display,
        placement(display),
    )
}

pub(crate) struct Pill {
    pub label: &'static str,
    pub route: String,
    pub title: &'static str,
    pub size: (f64, f64),
}

pub(crate) fn open_pill(
    app: &AppHandle,
    pill: Pill,
    display: &Display,
    placement: ((i32, i32), (u32, u32)),
) -> tauri::Result<()> {
    let scale = valid_scale(display.scale);
    let (position, size) = placement;
    let url = WebviewUrl::App(format!("index.html#/{}", pill.route).into());
    let window = WebviewWindowBuilder::new(app, pill.label, url)
        .e2e_browser_args()
        .title(pill.title)
        .inner_size(pill.size.0, pill.size.1)
        .decorations(false)
        .transparent(true)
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
    let position = PhysicalPosition::new(position.0, position.1);
    let size = PhysicalSize::new(size.0, size.1);
    #[cfg(target_os = "macos")]
    {
        let (position, size) = crate::overlay::logical_frame(position, size, scale);
        window.set_size(size)?;
        window.set_position(position)?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = scale;
        window.set_size(size)?;
        window.set_position(position)?;
    }
    crate::windows::show_without_focus(&window)
}

pub fn taken(app: &AppHandle, tally: StepsTally) {
    let _ = app.emit_to(LABEL, TAKEN_EVENT, tally);
}

pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL)
        && let Err(err) = window.destroy()
    {
        eprintln!("Grab-it: could not close the step capture pill: {err}");
    }
}

#[tauri::command]
#[specta::specta]
pub fn steps_bar_stop(app: AppHandle) {
    if crate::steps::is_running() {
        crate::steps::toggle(&app, crate::steps::Trigger::Keys);
    }
}

#[tauri::command]
#[specta::specta]
pub fn steps_bar_taken() -> StepsTally {
    crate::steps::tally()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_bar::Area;

    fn display(work: Area, scale: f64) -> Display {
        Display {
            key: "DP-1".into(),
            work,
            scale,
        }
    }

    #[test]
    fn the_pill_opens_at_the_top_centre_of_the_work_area() {
        let work = Area {
            x: 0,
            y: 25,
            width: 1920,
            height: 1055,
        };
        let ((x, y), size) = placement(&display(work, 1.0));
        assert_eq!(size, (296, 56));
        assert_eq!(x, (1920 - 296) / 2);
        assert_eq!(y, 25 + 12);
    }

    #[test]
    fn the_pill_is_sized_and_placed_in_the_display_pixels() {
        let work = Area {
            x: 2560,
            y: 50,
            width: 5120,
            height: 2830,
        };
        let ((x, y), size) = placement(&display(work, 2.0));
        assert_eq!(size, (592, 112));
        assert_eq!(x, 2560 + (5120 - 592) / 2);
        assert_eq!(y, 50 + 24);
    }

    #[test]
    fn the_pill_stays_inside_a_work_area_smaller_than_it() {
        let work = Area {
            x: -400,
            y: 0,
            width: 200,
            height: 40,
        };
        let ((x, y), _) = placement(&display(work, 1.0));
        assert_eq!((x, y), (-400, 0));
    }

    #[test]
    fn a_scale_that_is_not_a_number_counts_as_one() {
        let work = Area {
            x: 0,
            y: 0,
            width: 1000,
            height: 800,
        };
        let (_, size) = placement(&display(work, f64::NAN));
        assert_eq!(size, (296, 56));
    }
}
