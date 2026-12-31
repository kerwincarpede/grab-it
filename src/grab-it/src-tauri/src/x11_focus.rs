use std::{cell::Cell, time::Duration};

use gtk::{gdk, glib, prelude::*};

use crate::{overlay::TITLE, rt::WebviewWindow};

const CHECK_EVERY: Duration = Duration::from_millis(100);
const CHECKS: u8 = 30;

pub fn ask(window: &WebviewWindow) -> tauri::Result<()> {
    if crate::portal::is_wayland() {
        return Ok(());
    }
    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(window) = target.gtk_window() else {
            return;
        };
        window.realize();
        let Some(surface) = window.window() else {
            return;
        };
        surface.set_events(surface.events() | gdk::EventMask::PROPERTY_CHANGE_MASK);
        let Ok(surface) = surface.downcast::<gdkx11::X11Window>() else {
            return;
        };
        surface.set_user_time(gdkx11::functions::x11_get_server_time(&surface));
        window.connect_map_event(|window, _| {
            if let Some(surface) = window.window()
                && let Some(x11) = surface.downcast_ref::<gdkx11::X11Window>()
                && !another_overlay_is_active()
            {
                surface.focus(gdkx11::functions::x11_get_server_time(x11));
            }
            glib::Propagation::Proceed
        });
        keep_asking(&window);
    })
}

fn keep_asking(window: &gtk::ApplicationWindow) {
    let window = window.downgrade();
    let checks = Cell::new(0);
    glib::timeout_add_local(CHECK_EVERY, move || {
        let Some(window) = window.upgrade() else {
            return glib::ControlFlow::Break;
        };
        checks.set(checks.get() + 1);
        if !window.is_visible() {
            return if checks.get() < CHECKS {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            };
        }
        if another_overlay_is_active() || take_keyboard(&window) || checks.get() >= CHECKS {
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

fn another_overlay_is_active() -> bool {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|widget| widget.downcast::<gtk::Window>().ok())
        .any(|window| window.is_active() && window.title().is_some_and(|title| title == TITLE))
}

fn take_keyboard(window: &gtk::ApplicationWindow) -> bool {
    let (Some(surface), Some(seat)) = (
        window.window(),
        gdk::Display::default().and_then(|display| display.default_seat()),
    ) else {
        return false;
    };
    let grabbed = seat.grab(
        &surface,
        gdk::SeatCapabilities::KEYBOARD,
        true,
        None,
        None,
        None,
    );
    grabbed == gdk::GrabStatus::Success
}
