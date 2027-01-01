use image::RgbaImage;
use x11rb::{
    connection::Connection as _,
    protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, ImageFormat, MapState, Window},
    rust_connection::RustConnection,
};

use crate::capture::Rect;

const EVERY_DESKTOP: u32 = u32::MAX;
const WIDEST_FRAME: u32 = 1000;
const DEEPEST_FRAME: usize = 16;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _GTK_FRAME_EXTENTS,
        _NET_CURRENT_DESKTOP,
        _NET_FRAME_EXTENTS,
        _NET_SUPPORTING_WM_CHECK,
        _NET_WM_DESKTOP,
        _NET_WM_NAME,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        UTF8_STRING,
    }
}

pub struct Windows {
    conn: RustConnection,
    screen: usize,
    root: Window,
    atoms: Atoms,
    hidden_by_desktop: Option<u32>,
    frames_only_on_screen: bool,
}

impl Windows {
    pub fn open() -> Option<Self> {
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
        let mut windows = Self {
            conn,
            screen,
            root,
            atoms,
            hidden_by_desktop: None,
            frames_only_on_screen: false,
        };
        let manager = windows.manager_name().unwrap_or_default();
        if keeps_other_desktops_mapped(&manager) {
            windows.hidden_by_desktop = windows.number(root, atoms._NET_CURRENT_DESKTOP);
        }
        windows.frames_only_on_screen = manager.contains("KWin") && crate::compositor::is_running();
        Some(windows)
    }

    fn numbers(&self, window: Window, atom: Atom, kind: AtomEnum, length: u32) -> Vec<u32> {
        self.conn
            .get_property(false, window, atom, kind, 0, length)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .and_then(|reply| reply.value32().map(Iterator::collect))
            .unwrap_or_default()
    }

    fn number(&self, window: Window, atom: Atom) -> Option<u32> {
        self.numbers(window, atom, AtomEnum::CARDINAL, 1)
            .first()
            .copied()
    }

    fn manager_name(&self) -> Option<String> {
        let check = self.atoms._NET_SUPPORTING_WM_CHECK;
        let manager = *self
            .numbers(self.root, check, AtomEnum::WINDOW, 1)
            .first()?;
        let name = self
            .conn
            .get_property(
                false,
                manager,
                self.atoms._NET_WM_NAME,
                self.atoms.UTF8_STRING,
                0,
                64,
            )
            .ok()?
            .reply()
            .ok()?;
        String::from_utf8(name.value).ok()
    }

    pub fn shown(&self, window: Window) -> bool {
        let state = self
            .conn
            .get_window_attributes(window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|attributes| attributes.map_state);
        if state.is_some_and(|state| state != MapState::VIEWABLE) {
            return false;
        }
        if self.is_wallpaper(window) {
            return false;
        }
        self.hidden_by_desktop.is_none_or(|current| {
            on_desktop(self.number(window, self.atoms._NET_WM_DESKTOP), current)
        })
    }

    fn is_wallpaper(&self, window: Window) -> bool {
        self.numbers(window, self.atoms._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, 16)
            .contains(&self.atoms._NET_WM_WINDOW_TYPE_DESKTOP)
    }

    fn inside(&self, window: Window) -> Option<Rect> {
        let geometry = self.conn.get_geometry(window).ok()?;
        let corner = self
            .conn
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?;
        let (geometry, corner) = (geometry.reply().ok()?, corner.reply().ok()?);
        let whole = Rect {
            x: i32::from(corner.dst_x),
            y: i32::from(corner.dst_y),
            width: u32::from(geometry.width),
            height: u32::from(geometry.height),
        };
        let shadow = self.numbers(window, self.atoms._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL, 4);
        Some(without_shadow(whole, &shadow))
    }

    pub fn rect(&self, window: Window) -> Option<Rect> {
        let inside = self.inside(window)?;
        let extents = self.numbers(window, self.atoms._NET_FRAME_EXTENTS, AtomEnum::CARDINAL, 4);
        Some(with_frame(inside, &extents))
    }

    pub fn image(&self, window: Window) -> Result<RgbaImage, String> {
        let rect = self.rect(window).ok_or("the window was closed")?;
        let outer = self.outermost(window).ok_or("the window was closed")?;
        let corner = self
            .conn
            .translate_coordinates(outer, self.root, 0, 0)
            .map_err(|err| err.to_string())?
            .reply()
            .map_err(|err| err.to_string())?;
        let mut image = self.read(
            outer,
            Rect {
                x: rect.x - i32::from(corner.dst_x),
                y: rect.y - i32::from(corner.dst_y),
                ..rect
            },
        )?;
        if self.frames_only_on_screen {
            let inside = self.inside(window).ok_or("the window was closed")?;
            if inside != rect {
                self.take_frame_from_screen(&mut image, rect, inside)?;
            }
        }
        Ok(image)
    }

    fn take_frame_from_screen(
        &self,
        image: &mut RgbaImage,
        rect: Rect,
        inside: Rect,
    ) -> Result<(), String> {
        let root = self
            .conn
            .get_geometry(self.root)
            .map_err(|err| err.to_string())?
            .reply()
            .map_err(|err| err.to_string())?;
        let on_screen = overlap(
            rect,
            Rect {
                x: 0,
                y: 0,
                width: u32::from(root.width),
                height: u32::from(root.height),
            },
        );
        let shown = on_screen
            .map(|part| self.read(self.root, part).map(|image| (part, image)))
            .transpose()?;
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            let (x, y) = (rect.x + x as i32, rect.y + y as i32);
            if at(inside, x, y).is_some() {
                continue;
            }
            *pixel = shown
                .as_ref()
                .and_then(|(part, image)| at(*part, x, y).map(|(x, y)| *image.get_pixel(x, y)))
                .unwrap_or(image::Rgba([0; 4]));
        }
        Ok(())
    }

    fn read(&self, drawable: Window, area: Rect) -> Result<RgbaImage, String> {
        let short = |value: i32| i16::try_from(value).map_err(|err| err.to_string());
        let long = |value: u32| u16::try_from(value).map_err(|err| err.to_string());
        let reply = self
            .conn
            .get_image(
                ImageFormat::Z_PIXMAP,
                drawable,
                short(area.x)?,
                short(area.y)?,
                long(area.width)?,
                long(area.height)?,
                !0,
            )
            .map_err(|err| err.to_string())?
            .reply()
            .map_err(|err| err.to_string())?;
        let layout = crate::x11_shm::layout_of(&self.conn, self.screen, reply.depth, reply.visual)?;
        crate::x11_shm::decode_zpixmap(&reply.data, area.width, area.height, layout)
    }

    fn outermost(&self, window: Window) -> Option<Window> {
        let mut outer = window;
        for _ in 0..DEEPEST_FRAME {
            let parent = self.conn.query_tree(outer).ok()?.reply().ok()?.parent;
            if parent == self.root || parent == x11rb::NONE {
                return Some(outer);
            }
            outer = parent;
        }
        None
    }
}

fn at(rect: Rect, x: i32, y: i32) -> Option<(u32, u32)> {
    let x = u32::try_from(x - rect.x).ok()?;
    let y = u32::try_from(y - rect.y).ok()?;
    (x < rect.width && y < rect.height).then_some((x, y))
}

fn overlap(a: Rect, b: Rect) -> Option<Rect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let right = (a.x + a.width as i32).min(b.x + b.width as i32);
    let bottom = (a.y + a.height as i32).min(b.y + b.height as i32);
    (right > x && bottom > y).then(|| Rect {
        x,
        y,
        width: (right - x) as u32,
        height: (bottom - y) as u32,
    })
}

fn keeps_other_desktops_mapped(manager: &str) -> bool {
    ["GNOME Shell", "Mutter", "KWin"]
        .iter()
        .any(|name| manager.contains(name))
}

fn on_desktop(desktop: Option<u32>, current: u32) -> bool {
    desktop.is_none_or(|desktop| desktop == current || desktop == EVERY_DESKTOP)
}

fn without_shadow(whole: Rect, shadow: &[u32]) -> Rect {
    let &[left, right, top, bottom] = shadow else {
        return whole;
    };
    let less = |size: u32, before: u32, after: u32| {
        size.checked_sub(before.checked_add(after)?)
            .filter(|rest| *rest > 0)
    };
    match (
        less(whole.width, left, right),
        less(whole.height, top, bottom),
    ) {
        (Some(width), Some(height)) => Rect {
            x: whole.x + left as i32,
            y: whole.y + top as i32,
            width,
            height,
        },
        _ => whole,
    }
}

fn with_frame(inside: Rect, extents: &[u32]) -> Rect {
    let &[left, right, top, bottom] = extents else {
        return inside;
    };
    if extents.iter().any(|side| *side > WIDEST_FRAME) {
        return inside;
    }
    Rect {
        x: inside.x - left as i32,
        y: inside.y - top as i32,
        width: inside.width + left + right,
        height: inside.height + top + bottom,
    }
}

#[cfg(test)]
mod tests {
    use x11rb::{
        COPY_DEPTH_FROM_PARENT,
        protocol::xproto::{CreateWindowAux, PropMode, WindowClass},
        wrapper::ConnectionExt as _,
    };

    use super::*;

    const INSIDE: Rect = Rect {
        x: 105,
        y: 130,
        width: 400,
        height: 300,
    };

    #[test]
    fn a_window_reaches_as_far_as_its_frame() {
        assert_eq!(
            with_frame(INSIDE, &[5, 6, 30, 7]),
            Rect {
                x: 100,
                y: 100,
                width: 411,
                height: 337,
            }
        );
        assert_eq!(with_frame(INSIDE, &[]), INSIDE);
        assert_eq!(with_frame(INSIDE, &[0, 0, u32::MAX, 0]), INSIDE);
    }

    #[test]
    fn a_window_ends_where_the_shadow_around_it_begins() {
        assert_eq!(
            without_shadow(INSIDE, &[26, 26, 23, 29]),
            Rect {
                x: 131,
                y: 153,
                width: 348,
                height: 248,
            }
        );
        assert_eq!(without_shadow(INSIDE, &[]), INSIDE);
        assert_eq!(without_shadow(INSIDE, &[0; 4]), INSIDE);
        assert_eq!(without_shadow(INSIDE, &[200, 200, 0, 0]), INSIDE);
        assert_eq!(without_shadow(INSIDE, &[u32::MAX, 1, 0, 0]), INSIDE);
    }

    #[test]
    fn a_window_on_another_desktop_is_hidden_unless_it_is_on_all_of_them() {
        assert!(on_desktop(Some(1), 1));
        assert!(!on_desktop(Some(0), 1));
        assert!(on_desktop(Some(EVERY_DESKTOP), 1));
        assert!(on_desktop(None, 1));
    }

    #[test]
    fn only_managers_that_keep_hidden_windows_mapped_are_asked_for_the_desktop() {
        assert!(keeps_other_desktops_mapped("GNOME Shell"));
        assert!(keeps_other_desktops_mapped("Mutter (Muffin)"));
        assert!(keeps_other_desktops_mapped("KWin"));
        assert!(!keeps_other_desktops_mapped("i3"));
        assert!(!keeps_other_desktops_mapped("Xfwm4"));
    }

    fn painted(
        conn: &RustConnection,
        parent: Window,
        at: (i16, i16),
        size: (u16, u16),
        colour: u32,
    ) -> Window {
        let id = conn.generate_id().unwrap();
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            id,
            parent,
            at.0,
            at.1,
            size.0,
            size.1,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new()
                .background_pixel(colour)
                .override_redirect(1),
        )
        .unwrap();
        id
    }

    #[test]
    #[ignore = "requires a live X11 display (run under Xvfb)"]
    fn live_x11_windows_include_their_frame_and_leave_out_hidden_ones() {
        let windows = Windows::open().expect("connect to X11");
        let conn = &windows.conn;
        let frame = painted(conn, windows.root, (100, 60), (220, 150), 0x00ff_0000);
        let client = painted(conn, frame, (10, 30), (200, 110), 0x0000_00ff);
        conn.change_property32(
            PropMode::REPLACE,
            client,
            windows.atoms._NET_FRAME_EXTENTS,
            AtomEnum::CARDINAL,
            &[10, 10, 30, 10],
        )
        .unwrap();
        conn.map_window(client).unwrap();
        conn.sync().unwrap();
        assert!(!windows.shown(client), "its frame is not on screen yet");

        conn.map_window(frame).unwrap();
        conn.sync().unwrap();
        assert!(windows.shown(client));
        let whole = Rect {
            x: 100,
            y: 60,
            width: 220,
            height: 150,
        };
        assert_eq!(windows.rect(client), Some(whole));
        let image = windows.image(client).unwrap();
        assert_eq!(image.dimensions(), (220, 150));
        assert_eq!(image.get_pixel(110, 10).0, [255, 0, 0, 255]);
        assert_eq!(image.get_pixel(110, 80).0, [0, 0, 255, 255]);

        conn.unmap_window(frame).unwrap();
        conn.sync().unwrap();
        assert!(!windows.shown(client));
    }

    #[test]
    #[ignore = "requires a live X11 display (run under Xvfb)"]
    fn live_x11_windows_with_their_own_title_bar_are_saved_without_their_shadow() {
        let windows = Windows::open().expect("connect to X11");
        let conn = &windows.conn;
        let window = painted(conn, windows.root, (400, 50), (200, 120), 0x0000_ff00);
        let body = painted(conn, window, (20, 10), (160, 80), 0x0000_00ff);
        conn.change_property32(
            PropMode::REPLACE,
            window,
            windows.atoms._GTK_FRAME_EXTENTS,
            AtomEnum::CARDINAL,
            &[20, 20, 10, 30],
        )
        .unwrap();
        conn.map_window(body).unwrap();
        conn.map_window(window).unwrap();
        conn.sync().unwrap();

        let seen = Rect {
            x: 420,
            y: 60,
            width: 160,
            height: 80,
        };
        assert_eq!(windows.rect(window), Some(seen));
        let image = windows.image(window).unwrap();
        assert_eq!(image.dimensions(), (160, 80));
        assert!(image.pixels().all(|pixel| pixel.0 == [0, 0, 255, 255]));
    }

    #[test]
    #[ignore = "requires a live X11 display (run under Xvfb)"]
    fn live_x11_windows_leave_out_the_one_that_draws_the_wallpaper() {
        let windows = Windows::open().expect("connect to X11");
        let conn = &windows.conn;
        let desktop = painted(conn, windows.root, (700, 50), (300, 200), 0x0000_8080);
        let window = painted(conn, windows.root, (740, 90), (200, 120), 0x0000_ff00);
        conn.map_window(desktop).unwrap();
        conn.map_window(window).unwrap();
        conn.sync().unwrap();
        assert!(windows.shown(desktop));

        conn.change_property32(
            PropMode::REPLACE,
            desktop,
            windows.atoms._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[windows.atoms._NET_WM_WINDOW_TYPE_DESKTOP],
        )
        .unwrap();
        conn.sync().unwrap();
        assert!(!windows.shown(desktop));
        assert!(windows.shown(window));
    }

    #[test]
    #[ignore = "requires a live X11 display (run under Xvfb)"]
    fn live_x11_windows_under_kwin_take_their_title_bar_from_the_screen() {
        use x11rb::protocol::composite::{ConnectionExt as _, Redirect};

        const TITLE: [u8; 4] = [0, 255, 0, 255];
        const BODY: [u8; 4] = [0, 0, 255, 255];
        const UNPAINTED: [u8; 4] = [255, 0, 0, 255];
        let mut windows = Windows::open().expect("connect to X11");
        let conn = &windows.conn;
        conn.composite_query_version(0, 4).unwrap().reply().unwrap();
        let frame = painted(conn, windows.root, (-50, 400), (200, 130), 0x00ff_0000);
        let client = painted(conn, frame, (0, 30), (200, 100), 0x0000_00ff);
        let title = painted(conn, windows.root, (-50, 400), (200, 30), 0x0000_ff00);
        conn.change_property32(
            PropMode::REPLACE,
            client,
            windows.atoms._NET_FRAME_EXTENTS,
            AtomEnum::CARDINAL,
            &[0, 0, 30, 0],
        )
        .unwrap();
        conn.composite_redirect_window(frame, Redirect::AUTOMATIC)
            .unwrap();
        for window in [client, frame, title] {
            conn.map_window(window).unwrap();
        }
        conn.sync().unwrap();
        let image = windows.image(client).unwrap();
        assert_eq!(image.get_pixel(100, 10).0, UNPAINTED);

        windows.frames_only_on_screen = true;
        let image = windows.image(client).unwrap();
        assert_eq!(image.dimensions(), (200, 130));
        assert_eq!(image.get_pixel(100, 10).0, TITLE);
        assert_eq!(image.get_pixel(50, 29).0, TITLE);
        assert_eq!(image.get_pixel(49, 10).0, [0; 4]);
        assert_eq!(image.get_pixel(10, 30).0, BODY);
        assert_eq!(image.get_pixel(100, 80).0, BODY);
    }
}
