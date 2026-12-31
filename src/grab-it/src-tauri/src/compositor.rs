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
