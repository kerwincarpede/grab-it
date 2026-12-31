use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use x11rb::{
    connection::RequestConnection as _,
    protocol::{
        damage::{self, ConnectionExt as _},
        xfixes::{self, ConnectionExt as _},
        xproto::Rectangle,
    },
    rust_connection::RustConnection,
};

use crate::capture::Rect;

const CHECK_EVERY: Duration = Duration::from_millis(200);

static MISSES_CHANGES: AtomicBool = AtomicBool::new(false);

pub struct Watch {
    damage: damage::Damage,
    parts: xfixes::Region,
    area: xfixes::Region,
    rect: Rect,
    touched: bool,
    unsure: bool,
    read_at: Option<Instant>,
}

impl Watch {
    pub fn open(conn: &RustConnection, root: u32, rect: Rect) -> Option<Self> {
        if MISSES_CHANGES.load(Ordering::Relaxed) {
            return None;
        }
        Self::try_open(conn, root, rect)
            .map_err(|err| eprintln!("Grab-it: every frame is compared, without XDamage: {err}"))
            .ok()
    }

    fn try_open(conn: &RustConnection, root: u32, rect: Rect) -> Result<Self, String> {
        for name in [damage::X11_EXTENSION_NAME, xfixes::X11_EXTENSION_NAME] {
            conn.extension_information(name)
                .map_err(said)?
                .ok_or_else(|| format!("the X server has no {name}"))?;
        }
        conn.xfixes_query_version(5, 0)
            .map_err(said)?
            .reply()
            .map_err(said)?;
        conn.damage_query_version(1, 1)
            .map_err(said)?
            .reply()
            .map_err(said)?;
        let id = || x11rb::connection::Connection::generate_id(conn).map_err(said);
        let (damage, parts, area) = (id()?, id()?, id()?);
        conn.xfixes_create_region(parts, &[]).map_err(said)?;
        conn.xfixes_create_region(area, &[rectangle(rect)?])
            .map_err(said)?;
        conn.damage_create(damage, root, damage::ReportLevel::NON_EMPTY)
            .map_err(said)?
            .check()
            .map_err(said)?;
        Ok(Self {
            damage,
            parts,
            area,
            rect,
            touched: true,
            unsure: false,
            read_at: None,
        })
    }

    fn drawn_on(&self, conn: &RustConnection) -> Result<bool, String> {
        conn.damage_subtract(self.damage, x11rb::NONE, self.parts)
            .map_err(said)?;
        conn.xfixes_intersect_region(self.parts, self.area, self.parts)
            .map_err(said)?;
        let drawn = conn
            .xfixes_fetch_region(self.parts)
            .map_err(said)?
            .reply()
            .map_err(said)?;
        Ok(!drawn.rectangles.is_empty())
    }

    pub fn may_have_changed(
        &mut self,
        conn: &RustConnection,
        rect: Rect,
        now: Instant,
    ) -> Result<bool, String> {
        if self.rect != rect {
            conn.xfixes_set_region(self.area, &[rectangle(rect)?])
                .map_err(said)?;
            self.rect = rect;
            self.touched = true;
        }
        self.touched |= self.drawn_on(conn)?;
        let due = self
            .read_at
            .is_none_or(|at| now.saturating_duration_since(at) >= CHECK_EVERY);
        self.unsure = due && !self.touched;
        Ok(self.touched || due)
    }

    pub fn was_read(
        &mut self,
        conn: &RustConnection,
        changed: bool,
        now: Instant,
    ) -> Result<(), String> {
        let unsure = std::mem::take(&mut self.unsure);
        self.touched = false;
        self.read_at = Some(now);
        if unsure && changed {
            self.touched = true;
            if !self.drawn_on(conn)? {
                MISSES_CHANGES.store(true, Ordering::Relaxed);
                return Err("it missed a change".to_owned());
            }
        }
        Ok(())
    }
}

fn said(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn rectangle(rect: Rect) -> Result<Rectangle, String> {
    let place = |value: i32| i16::try_from(value).map_err(said);
    let length = |value: u32| u16::try_from(value).map_err(said);
    Ok(Rectangle {
        x: place(rect.x)?,
        y: place(rect.y)?,
        width: length(rect.width)?,
        height: length(rect.height)?,
    })
}
