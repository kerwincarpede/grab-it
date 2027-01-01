#[cfg(target_os = "linux")]
pub fn is_running() -> bool {
    use x11rb::{connection::Connection as _, protocol::xproto::ConnectionExt as _};

    if crate::portal::is_wayland() {
        return true;
    }
    let owner = || {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let name = format!("_NET_WM_CM_S{screen}");
        let atom = conn
            .intern_atom(false, name.as_bytes())
            .ok()?
            .reply()
            .ok()?;
        let owner = conn.get_selection_owner(atom.atom).ok()?.reply().ok()?;
        conn.flush().ok()?;
        Some(owner.owner)
    };
    owner().is_none_or(|owner| owner != x11rb::NONE)
}

#[cfg(not(target_os = "linux"))]
pub fn is_running() -> bool {
    true
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub type Strip = (i32, i32, i32, i32);

#[cfg(target_os = "linux")]
pub fn cut(window: &crate::rt::WebviewWindow, strips: &[Strip]) {
    use gtk::{cairo, prelude::WidgetExt};

    let Ok(window) = window.gtk_window() else {
        return;
    };
    let region = cairo::Region::create();
    for &(x, y, width, height) in strips {
        let _ = region.union_rectangle(&cairo::RectangleInt::new(x, y, width, height));
    }
    window.shape_combine_region(Some(&region));
    window.display().flush();
}

#[cfg(target_os = "linux")]
pub fn uncut(window: &crate::rt::WebviewWindow) {
    use gtk::prelude::WidgetExt;

    if let Ok(window) = window.gtk_window() {
        window.shape_combine_region(None);
        window.display().flush();
    }
}

#[cfg(target_os = "linux")]
pub fn cut_while_absent(window: &crate::rt::WebviewWindow, strips: Vec<Strip>) {
    use gtk::prelude::ObjectExt;

    let Ok(widget) = window.gtk_window() else {
        return;
    };
    let window = window.clone();
    let shape = move || {
        if is_running() {
            uncut(&window);
        } else {
            cut(&window, &strips);
        }
    };
    shape();
    widget.connect_local("composited-changed", false, move |_| {
        shape();
        None
    });
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn rounded((left, top, width, height): Strip, radius: i32) -> Vec<Strip> {
    let radius = radius.clamp(0, width.min(height) / 2);
    let inset = |row: i32| {
        let from_edge = row.min(height - 1 - row);
        let into = f64::from(radius) - f64::from(from_edge) - 0.5;
        if into <= 0.0 {
            return 0;
        }
        let across = (f64::from(radius).powi(2) - into * into).max(0.0).sqrt();
        (f64::from(radius) - across).round() as i32
    };
    (0..height.max(0))
        .map(|row| (left + inset(row), top + row, width - 2 * inset(row), 1))
        .filter(|(_, _, width, _)| *width > 0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rounded_shape_loses_only_its_corners() {
        let strips = rounded((5, 10, 40, 20), 6);
        assert_eq!(strips.len(), 20);
        assert_eq!(strips[10], (5, 20, 40, 1));
        let (left, top, width, _) = strips[0];
        assert_eq!(top, 10);
        assert!((8..=10).contains(&left), "{left}");
        assert_eq!(left - 5, 45 - (left + width));
        assert_eq!((strips[19].0, strips[19].2), (left, width));
        assert_eq!(rounded((0, 0, 10, 4), 0), rounded((0, 0, 10, 4), -3));
        assert!(rounded((0, 0, 0, 0), 5).is_empty());
        let circle = rounded((0, 0, 50, 50), 999);
        assert_eq!(circle[25], (0, 25, 50, 1));
        assert!(circle[0].2 < 16);
    }
}
