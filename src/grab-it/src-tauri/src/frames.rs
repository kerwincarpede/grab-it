use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use image::RgbaImage;

use crate::{
    capture::Rect,
    pixel_format::NativeFrame,
    pointer::{Pointer, pointer_in_frame},
    screen::MonitorInfo,
};

pub struct Grabbed {
    pub image: RgbaImage,
    pub pointer: Option<(i32, i32)>,
}

pub enum NativeGrab {
    Frame {
        frame: NativeFrame,
        pointer: Option<(i32, i32)>,
        generation: Option<u64>,
    },
    Unchanged {
        pointer: Option<(i32, i32)>,
    },
}

pub trait FrameSource {
    fn grab(&mut self) -> Result<Grabbed, String>;
    fn grab_native(&mut self, _reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
        let Grabbed { image, pointer } = self.grab()?;
        Ok(NativeGrab::Frame {
            frame: NativeFrame::from_rgba(image),
            pointer,
            generation: None,
        })
    }
    fn recycle(&mut self, _frame: NativeFrame) {}
    fn settle(&mut self, _timeout: Duration) -> bool {
        true
    }
    fn hides_pointer(&self) -> bool {
        true
    }
    fn interrupted(&mut self) -> bool {
        false
    }
    fn stopped_by_user(&self) -> bool {
        false
    }
}

const RETRY_FOR: Duration = Duration::from_secs(60);
const REOPEN_EVERY: Duration = Duration::from_secs(2);
const GONE_FOR: Duration = Duration::from_secs(10);

enum Reopened {
    Source(Box<dyn FrameSource>),
    NotYet,
    MonitorGone,
}

struct Interruption {
    since: Instant,
    tried_at: Instant,
    gone_since: Option<Instant>,
}

struct Lasting<R> {
    source: Box<dyn FrameSource>,
    reopen: R,
    interruption: Option<Interruption>,
}

impl<R: FnMut() -> Reopened> Lasting<R> {
    fn interrupted_at(&mut self, now: Instant) -> bool {
        if self.source.stopped_by_user() {
            return false;
        }
        let interruption = self.interruption.get_or_insert(Interruption {
            since: now,
            tried_at: now,
            gone_since: None,
        });
        if now.duration_since(interruption.since) >= RETRY_FOR {
            return false;
        }
        if now.duration_since(interruption.tried_at) < REOPEN_EVERY {
            return true;
        }
        interruption.tried_at = now;
        match (self.reopen)() {
            Reopened::Source(source) => {
                self.source = source;
                interruption.gone_since = None;
            }
            Reopened::NotYet => interruption.gone_since = None,
            Reopened::MonitorGone => {
                let gone_since = *interruption.gone_since.get_or_insert(now);
                return now.duration_since(gone_since) < GONE_FOR;
            }
        }
        true
    }
}

impl<R: FnMut() -> Reopened> FrameSource for Lasting<R> {
    fn grab(&mut self) -> Result<Grabbed, String> {
        let grabbed = self.source.grab()?;
        self.interruption = None;
        Ok(grabbed)
    }

    fn grab_native(&mut self, reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
        let grabbed = self.source.grab_native(reuse_generation)?;
        self.interruption = None;
        Ok(grabbed)
    }

    fn recycle(&mut self, frame: NativeFrame) {
        self.source.recycle(frame);
    }

    fn interrupted(&mut self) -> bool {
        self.interrupted_at(Instant::now())
    }

    fn stopped_by_user(&self) -> bool {
        self.source.stopped_by_user()
    }
}

fn same_monitor(monitors: &[MonitorInfo], wanted: &MonitorInfo) -> Option<MonitorInfo> {
    monitors
        .iter()
        .find(|monitor| {
            **monitor
                == MonitorInfo {
                    index: monitor.index,
                    is_primary: monitor.is_primary,
                    ..wanted.clone()
                }
        })
        .cloned()
}

pub fn open_lasting(
    monitor: &MonitorInfo,
    rect: Rect,
    fps: u32,
    show_cursor: bool,
) -> Result<Box<dyn FrameSource>, String> {
    let source = open(monitor, rect, fps, show_cursor)?;
    let wanted = monitor.clone();
    Ok(Box::new(Lasting {
        source,
        reopen: move || match crate::screen::monitors() {
            Ok(monitors) => match same_monitor(&monitors, &wanted) {
                Some(monitor) => reopen(&monitor, rect, fps, show_cursor).map_or_else(
                    |err| {
                        eprintln!("Grab-it: could not reopen the screen: {err}");
                        Reopened::NotYet
                    },
                    Reopened::Source,
                ),
                None => Reopened::MonitorGone,
            },
            Err(_) => Reopened::NotYet,
        },
        interruption: None,
    }))
}

#[cfg(target_os = "windows")]
fn reopen(
    monitor: &MonitorInfo,
    rect: Rect,
    _fps: u32,
    show_cursor: bool,
) -> Result<Box<dyn FrameSource>, String> {
    Ok(Box::new(win::Duplication::open_when_ready(
        monitor,
        rect,
        show_cursor,
    )?))
}

#[cfg(not(target_os = "windows"))]
use open as reopen;

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn keep_open<S>(
    stopping: &AtomicBool,
    every: Duration,
    mut open: impl FnMut() -> Option<S>,
    mut run: impl FnMut(S),
) {
    const STOP_POLL: Duration = Duration::from_millis(20);
    while !stopping.load(Ordering::SeqCst) {
        if let Some(opened) = open() {
            run(opened);
        }
        let again = Instant::now() + every;
        while !stopping.load(Ordering::SeqCst) && Instant::now() < again {
            std::thread::sleep(STOP_POLL.min(every));
        }
    }
}

pub fn open(
    monitor: &MonitorInfo,
    rect: Rect,
    fps: u32,
    show_cursor: bool,
) -> Result<Box<dyn FrameSource>, String> {
    #[cfg(target_os = "macos")]
    {
        if crate::screencapturekit::stream_available() {
            match mac::ScreenStream::open(monitor, rect, fps, show_cursor) {
                Ok(source) => return Ok(Box::new(source)),
                Err(err) => eprintln!("Grab-it: recording without ScreenCaptureKit: {err}"),
            }
        }
        match mac::ScreenInput::open(monitor, rect, fps, show_cursor) {
            Ok(source) => return Ok(Box::new(source)),
            Err(err) => eprintln!("Grab-it: recording without AVFoundation: {err}"),
        }
    }
    #[cfg(target_os = "windows")]
    match win::Duplication::open(monitor, rect, show_cursor) {
        Ok(source) => return Ok(Box::new(source)),
        Err(err) => eprintln!("Grab-it: recording without desktop duplication: {err}"),
    }
    #[cfg(target_os = "linux")]
    if crate::x11_shm::should_use() {
        match x11::ShmSource::open(monitor, rect, show_cursor) {
            Ok(source) => return Ok(Box::new(source)),
            Err(err) => eprintln!("Grab-it: recording without MIT-SHM: {err}"),
        }
    }
    let _ = fps;
    Ok(Box::new(RegionSource::open(monitor, rect, show_cursor)?))
}

#[cfg(all(feature = "bench", target_os = "linux"))]
pub fn open_without_shm(
    monitor: &MonitorInfo,
    rect: Rect,
    show_cursor: bool,
) -> Result<Box<dyn FrameSource>, String> {
    Ok(Box::new(RegionSource::open(monitor, rect, show_cursor)?))
}

pub fn open_synchronous(monitor: &MonitorInfo, rect: Rect) -> Result<Box<dyn FrameSource>, String> {
    #[cfg(target_os = "linux")]
    if crate::x11_shm::should_use()
        && let Ok(source) = x11::ShmSource::open(monitor, rect, false)
    {
        return Ok(Box::new(source));
    }
    Ok(Box::new(RegionSource::open(monitor, rect, false)?))
}

pub fn crop_rows_raw(
    raw: &[u8],
    width: u32,
    height: u32,
    pitch: usize,
    rect: Rect,
) -> Option<(u32, u32, Vec<u8>)> {
    let rect = crate::capture::clip_rect(rect, (width, height))?;
    let row_bytes = rect.width as usize * 4;
    if rect.x == 0 && rect.y == 0 && rect.width == width && pitch == row_bytes {
        let total = row_bytes.checked_mul(rect.height as usize)?;
        return Some((rect.width, rect.height, raw.get(..total)?.to_vec()));
    }
    let mut out = Vec::with_capacity(row_bytes.checked_mul(rect.height as usize)?);
    for row in 0..rect.height as usize {
        let start = (rect.y as usize + row) * pitch + rect.x as usize * 4;
        out.extend_from_slice(raw.get(start..start + row_bytes)?);
    }
    Some((rect.width, rect.height, out))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Rotation {
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

#[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
fn crop_rotated(
    raw: &[u8],
    (width, height): (u32, u32),
    pitch: usize,
    rect: Rect,
    rotation: Rotation,
) -> Option<(u32, u32, Vec<u8>)> {
    use rayon::prelude::*;

    let desktop = match rotation {
        Rotation::None => return crop_rows_raw(raw, width, height, pitch, rect),
        Rotation::Half => (width, height),
        Rotation::Quarter | Rotation::ThreeQuarters => (height, width),
    };
    let rect = crate::capture::clip_rect(rect, desktop)?;
    raw.get(..pitch.checked_mul(height as usize)?)?;
    let (last_x, last_y) = (width as usize - 1, height as usize - 1);
    let (left, top) = (rect.x as usize, rect.y as usize);
    let row_bytes = rect.width as usize * 4;
    let mut out = vec![0u8; row_bytes * rect.height as usize];
    out.par_chunks_mut(row_bytes)
        .enumerate()
        .for_each(|(row, pixels)| {
            let y = top + row;
            for (column, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = left + column;
                let (from_x, from_y) = match rotation {
                    Rotation::None => (x, y),
                    Rotation::Quarter => (y, last_y - x),
                    Rotation::Half => (last_x - x, last_y - y),
                    Rotation::ThreeQuarters => (last_x - y, x),
                };
                let at = from_y * pitch + from_x * 4;
                pixel.copy_from_slice(&raw[at..at + 4]);
            }
        });
    Some((rect.width, rect.height, out))
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn crop_rows(
    raw: &[u8],
    width: u32,
    height: u32,
    pitch: usize,
    rect: Rect,
) -> Option<RgbaImage> {
    let (w, h, out) = crop_rows_raw(raw, width, height, pitch, rect)?;
    RgbaImage::from_raw(w, h, out)
}

#[cfg(target_os = "linux")]
struct X11BgraReader {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
}

#[cfg(target_os = "linux")]
impl X11BgraReader {
    fn open() -> Option<Self> {
        use x11rb::{connection::Connection as _, protocol::xproto::ImageOrder};
        if crate::portal::is_wayland() {
            return None;
        }
        let (conn, screen_num) = x11rb::connect(None).ok()?;
        let setup = conn.setup();
        if setup.image_byte_order != ImageOrder::LSB_FIRST {
            return None;
        }
        let screen = setup.roots.get(screen_num)?;
        if screen.root_depth != 24 && screen.root_depth != 32 {
            return None;
        }
        let bpp = setup
            .pixmap_formats
            .iter()
            .find(|fmt| fmt.depth == screen.root_depth)?
            .bits_per_pixel;
        if bpp != 32 {
            return None;
        }
        let visual_is_bgrx = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == screen.root_depth)
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.visual_id == screen.root_visual)
            .is_some_and(|v| {
                v.red_mask == 0x00ff_0000
                    && v.green_mask == 0x0000_ff00
                    && v.blue_mask == 0x0000_00ff
            });
        if !visual_is_bgrx {
            return None;
        }
        let root = screen.root;
        Some(Self { conn, root })
    }

    fn grab(&self, origin: (i32, i32), rect: Rect) -> Option<NativeFrame> {
        use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat};
        if rect.x < 0 || rect.y < 0 || rect.width == 0 || rect.height == 0 {
            return None;
        }
        let x = i16::try_from(origin.0.checked_add(rect.x)?).ok()?;
        let y = i16::try_from(origin.1.checked_add(rect.y)?).ok()?;
        let width = u16::try_from(rect.width).ok()?;
        let height = u16::try_from(rect.height).ok()?;
        let reply = self
            .conn
            .get_image(ImageFormat::Z_PIXMAP, self.root, x, y, width, height, !0)
            .ok()?
            .reply()
            .ok()?;
        NativeFrame::from_raw(
            rect.width,
            rect.height,
            crate::pixel_format::ColorOrder::Bgra,
            reply.data,
        )
    }
}

struct WholeDisplay {
    size: Option<(u32, u32)>,
    asked_at: Option<Instant>,
    changed: bool,
}

impl WholeDisplay {
    fn new(rect: Rect, size: (u32, u32), scale: f64) -> Self {
        let pixels = |length: u32| (f64::from(length) * scale).round() as u32;
        let whole = rect.x <= 0
            && rect.y <= 0
            && rect.width >= pixels(size.0)
            && rect.height >= pixels(size.1);
        Self {
            size: whole.then_some(size),
            asked_at: None,
            changed: false,
        }
    }

    fn of(info: &MonitorInfo, rect: Rect) -> Self {
        Self::new(rect, (info.width, info.height), desktop_scale(info))
    }

    fn check(
        &mut self,
        now: Instant,
        size: impl FnOnce() -> Option<(u32, u32)>,
    ) -> Result<(), String> {
        const EVERY: Duration = Duration::from_secs(1);
        let due = self
            .asked_at
            .is_none_or(|asked| now.saturating_duration_since(asked) >= EVERY);
        if let Some(recorded) = self.size.filter(|_| due) {
            self.asked_at = Some(now);
            self.changed = size().map_or(self.changed, |now| now != recorded);
        }
        if self.changed {
            Err("the recorded display changed size".to_owned())
        } else {
            Ok(())
        }
    }
}

struct RegionSource {
    whole: WholeDisplay,
    monitor: crate::screen::Monitor,
    rect: Rect,
    origin: (i32, i32),
    scale: f64,
    show_cursor: bool,
    pointer: Option<Pointer>,
    #[cfg(target_os = "linux")]
    x11: Option<X11BgraReader>,
    #[cfg(target_os = "macos")]
    sc_region: Option<crate::screencapturekit::RegionConfig>,
}

impl RegionSource {
    fn open(info: &MonitorInfo, rect: Rect, show_cursor: bool) -> Result<Self, String> {
        let monitors = crate::screen::Monitor::all()
            .map_err(|err| format!("could not list monitors: {err}"))?;
        let monitor = monitors
            .into_iter()
            .nth(info.index)
            .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?;
        Ok(Self {
            whole: WholeDisplay::of(info, rect),
            monitor,
            rect,
            origin: (info.x, info.y),
            scale: desktop_scale(info),
            show_cursor,
            pointer: Pointer::open(),
            #[cfg(target_os = "linux")]
            x11: X11BgraReader::open(),
            #[cfg(target_os = "macos")]
            sc_region: crate::screencapturekit::region_config(info, rect),
        })
    }

    #[cfg(not(target_os = "macos"))]
    fn grab_image(&self) -> Result<RgbaImage, String> {
        let rect = self.rect;
        if rect.x < 0 || rect.y < 0 {
            return Err("the recorded area is off screen".to_owned());
        }
        self.monitor
            .capture_region(rect.x as u32, rect.y as u32, rect.width, rect.height)
            .map_err(|err| format!("could not capture the recorded area: {err}"))
    }

    #[cfg(target_os = "macos")]
    fn grab_image(&self) -> Result<RgbaImage, String> {
        if crate::screencapturekit::screenshot_available()
            && let Ok(display_id) = self.monitor.id()
            && let Some(region) = self.sc_region
        {
            match crate::screencapturekit::capture_display_region(display_id, region) {
                Ok(image) => return Ok(image),
                Err(err) => {
                    eprintln!("Grab-it: synchronous capture without ScreenCaptureKit: {err}");
                }
            }
        }
        let image = self
            .monitor
            .capture_image()
            .map_err(|err| format!("could not capture the monitor: {err}"))?;
        crate::capture::crop(&image, self.rect)
            .ok_or_else(|| "the recorded area is off screen".to_owned())
    }

    fn grab_raw(&self) -> Result<NativeFrame, String> {
        #[cfg(target_os = "linux")]
        if let Some(x11) = &self.x11
            && let Some(frame) = x11.grab(self.origin, self.rect)
        {
            return Ok(frame);
        }
        Ok(NativeFrame::from_rgba(self.grab_image()?))
    }
}

impl FrameSource for RegionSource {
    fn grab(&mut self) -> Result<Grabbed, String> {
        match self.grab_native(None)? {
            NativeGrab::Frame { frame, pointer, .. } => Ok(Grabbed {
                image: frame.into_rgba(),
                pointer,
            }),
            NativeGrab::Unchanged { .. } => {
                unreachable!("grab_native(None) always returns a frame")
            }
        }
    }

    fn grab_native(&mut self, _reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
        self.whole.check(Instant::now(), || {
            crate::screen::monitor_size(&self.monitor)
        })?;
        let mut frame = self.grab_raw()?;
        let (origin, scale, rect, show) = (self.origin, self.scale, self.rect, self.show_cursor);
        let pointer = self.pointer.as_mut().and_then(|pointer| {
            let at = pointer_in_frame(pointer.position()?, origin, scale, rect);
            if show {
                pointer.draw(&mut frame, at);
            }
            Some(at)
        });
        Ok(NativeGrab::Frame {
            frame,
            pointer,
            generation: None,
        })
    }
}

fn desktop_scale(info: &MonitorInfo) -> f64 {
    if cfg!(target_os = "macos") && info.scale_factor.is_finite() && info.scale_factor > 0.0 {
        info.scale_factor
    } else {
        1.0
    }
}

#[cfg(target_os = "linux")]
mod x11 {
    use std::time::Instant;

    use super::{FrameSource, Grabbed, NativeGrab, WholeDisplay, desktop_scale};
    use crate::{
        capture::Rect,
        pixel_format::NativeFrame,
        pointer::{Pointer, pointer_in_frame},
        screen::MonitorInfo,
        x11_shm::{X11ShmCapturer, capture_rect_in_root},
    };

    pub struct ShmSource {
        capturer: X11ShmCapturer,
        whole: WholeDisplay,
        monitor_id: u32,
        rect: Rect,
        monitor_origin: (i32, i32),
        root_rect: Rect,
        scale: f64,
        show_cursor: bool,
        pointer: Option<Pointer>,
        fallback_monitor: crate::screen::Monitor,
        use_fallback: bool,
        moved: bool,
        drawn: Option<((f64, f64), Option<u32>)>,
        generation: u64,
        buffer: Vec<u8>,
    }

    impl ShmSource {
        pub fn open(info: &MonitorInfo, rect: Rect, show_cursor: bool) -> Result<Self, String> {
            if rect.x < 0 || rect.y < 0 || rect.width == 0 || rect.height == 0 {
                return Err("the recorded area is off screen".to_owned());
            }
            let monitors = crate::screen::Monitor::all()
                .map_err(|err| format!("could not list monitors: {err}"))?;
            let fallback_monitor = monitors
                .into_iter()
                .nth(info.index)
                .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?;
            let monitor_id = fallback_monitor
                .id()
                .map_err(|err| format!("could not read monitor id: {err}"))?;

            let mut capturer = X11ShmCapturer::connect()?;
            let monitor_rect = capturer.monitor_rect(monitor_id)?;
            let root_size = capturer.root_size()?;
            let root_rect = capture_rect_in_root(monitor_rect, rect, root_size)?;
            capturer.prepare_for(root_rect.width, root_rect.height)?;
            capturer.subscribe_randr_changes();
            capturer.watch(root_rect);

            Ok(Self {
                capturer,
                whole: WholeDisplay::new(rect, (monitor_rect.width, monitor_rect.height), 1.0),
                monitor_id,
                rect,
                monitor_origin: (monitor_rect.x, monitor_rect.y),
                root_rect,
                scale: desktop_scale(info),
                show_cursor,
                pointer: Pointer::open(),
                fallback_monitor,
                use_fallback: false,
                moved: false,
                drawn: None,
                generation: 0,
                buffer: Vec::new(),
            })
        }

        fn grab_fallback(&mut self) -> Result<NativeFrame, String> {
            self.whole.check(Instant::now(), || {
                crate::screen::monitor_size(&self.fallback_monitor)
            })?;
            self.fallback_monitor
                .capture_region(
                    self.rect.x as u32,
                    self.rect.y as u32,
                    self.rect.width,
                    self.rect.height,
                )
                .map(NativeFrame::from_rgba)
                .map_err(|err| format!("could not capture the recorded area: {err}"))
        }

        fn read(&mut self, may_reuse: bool) -> Result<Option<NativeFrame>, String> {
            if may_reuse && !self.capturer.may_have_changed(self.root_rect) {
                return Ok(None);
            }
            let buffer = std::mem::take(&mut self.buffer);
            let read = self.capturer.read_root_rect(self.root_rect)?;
            if may_reuse && !read.changed {
                self.buffer = buffer;
                return Ok(None);
            }
            read.into_frame(buffer).map(Some)
        }

        fn grab_frame(&mut self, may_reuse: bool) -> Result<Option<NativeFrame>, String> {
            if self.use_fallback {
                return self.grab_fallback().map(Some);
            }
            self.moved |= self.capturer.take_randr_change();
            if self.moved {
                self.refresh_bounds()?;
                self.moved = false;
            }
            self.read(may_reuse)
                .or_else(|err| self.recover_or_fallback(err).map(Some))
        }

        fn refresh_bounds(&mut self) -> Result<(), String> {
            let monitor_rect = self.capturer.monitor_rect(self.monitor_id)?;
            self.whole.asked_at = None;
            self.whole.check(Instant::now(), || {
                Some((monitor_rect.width, monitor_rect.height))
            })?;
            let root_size = self.capturer.root_size()?;
            let updated = capture_rect_in_root(monitor_rect, self.rect, root_size)?;
            self.monitor_origin = (monitor_rect.x, monitor_rect.y);
            self.root_rect = updated;
            Ok(())
        }

        fn recover_or_fallback(&mut self, initial_err: String) -> Result<NativeFrame, String> {
            if let (Ok(monitor_rect), Ok(root_size)) = (
                self.capturer.monitor_rect(self.monitor_id),
                self.capturer.root_size(),
            ) {
                let updated = capture_rect_in_root(monitor_rect, self.rect, root_size)?;
                if updated != self.root_rect {
                    self.monitor_origin = (monitor_rect.x, monitor_rect.y);
                    self.root_rect = updated;
                    if let Ok(Some(frame)) = self.read(false) {
                        return Ok(frame);
                    }
                }
            } else if let Ok(monitors) = self.capturer.randr_monitors()
                && crate::x11_shm::resolve_monitor_rect(&monitors, self.monitor_id).is_none()
            {
                return Err("the monitor is no longer connected".to_owned());
            }

            eprintln!("Grab-it: recording without MIT-SHM after an error: {initial_err}");
            self.use_fallback = true;
            self.grab_fallback()
        }
    }

    impl FrameSource for ShmSource {
        fn grab(&mut self) -> Result<Grabbed, String> {
            match self.grab_native(None)? {
                NativeGrab::Frame { frame, pointer, .. } => Ok(Grabbed {
                    image: frame.into_rgba(),
                    pointer,
                }),
                NativeGrab::Unchanged { .. } => {
                    unreachable!("grab_native(None) always returns a frame")
                }
            }
        }

        fn grab_native(&mut self, reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
            let position = self.pointer.as_mut().and_then(Pointer::position);
            let serial = self.pointer.as_ref().and_then(Pointer::serial);
            let drawn = position
                .filter(|_| self.show_cursor)
                .map(|position| (position, serial));
            let may_reuse = reuse_generation == Some(self.generation) && drawn == self.drawn;
            let frame = self.grab_frame(may_reuse)?;
            let at = position.map(|position| {
                pointer_in_frame(position, self.monitor_origin, self.scale, self.rect)
            });
            let Some(mut frame) = frame else {
                return Ok(NativeGrab::Unchanged { pointer: at });
            };
            if let (true, Some(pointer), Some(at)) = (self.show_cursor, self.pointer.as_mut(), at) {
                pointer.draw(&mut frame, at);
            }
            self.drawn = drawn;
            self.generation += 1;
            Ok(NativeGrab::Frame {
                frame,
                pointer: at,
                generation: Some(self.generation),
            })
        }

        fn recycle(&mut self, frame: NativeFrame) {
            self.buffer = frame.data;
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::{
        slice,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use windows::{
        Win32::{
            Foundation::{HMODULE, POINT, RECT},
            Graphics::{
                Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
                Direct3D11::{
                    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    D3D11_CREATE_DEVICE_SINGLETHREADED, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
                    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
                    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource,
                    ID3D11Texture2D,
                },
                Dxgi::{
                    Common::{
                        DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB,
                        DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180,
                        DXGI_MODE_ROTATION_ROTATE270,
                    },
                    CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
                    DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter, IDXGIDevice, IDXGIFactory1,
                    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
                },
                Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
            },
        },
        core::Interface,
    };

    use super::{
        FrameSource, Grabbed, NativeGrab, REOPEN_EVERY, RegionSource, Rotation, crop_rotated,
        keep_open,
    };
    use crate::{
        capture::Rect,
        pixel_format::{ColorOrder, NativeFrame},
        pointer::pointer_in_frame,
        screen::MonitorInfo,
    };

    const ACQUIRE_TIMEOUT_MS: u32 = 50;
    const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

    type Latest = Arc<Mutex<Option<(u64, Arc<NativeFrame>)>>>;

    struct Opened {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        duplication: IDXGIOutputDuplication,
        place: RECT,
    }

    unsafe fn open_duplication(h_monitor: HMONITOR, monitor_id: u32) -> Result<Opened, String> {
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|err| format!("CreateDXGIFactory1: {err}"))?;
            let mut adapter_index = 0;
            loop {
                let adapter = match factory.EnumAdapters1(adapter_index) {
                    Ok(adapter) => adapter,
                    Err(err) if err.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(err) => return Err(format!("EnumAdapters1: {err}")),
                };
                adapter_index += 1;

                let mut output_index = 0;
                loop {
                    let output = match adapter.EnumOutputs(output_index) {
                        Ok(output) => output,
                        Err(err) if err.code() == DXGI_ERROR_NOT_FOUND => break,
                        Err(err) => return Err(format!("EnumOutputs: {err}")),
                    };
                    output_index += 1;

                    let desc = output
                        .GetDesc()
                        .map_err(|err| format!("IDXGIOutput::GetDesc: {err}"))?;
                    let matches = if !h_monitor.is_invalid() {
                        desc.Monitor == h_monitor
                    } else {
                        desc.Monitor.0 as usize as u32 == monitor_id
                    };
                    if !matches {
                        continue;
                    }

                    let base_adapter: IDXGIAdapter = adapter
                        .cast()
                        .map_err(|err| format!("IDXGIAdapter cast: {err}"))?;
                    let mut d3d_device = None;
                    let mut d3d_context = None;
                    D3D11CreateDevice(
                        Some(&base_adapter),
                        D3D_DRIVER_TYPE_UNKNOWN,
                        HMODULE::default(),
                        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
                        None,
                        D3D11_SDK_VERSION,
                        Some(&mut d3d_device),
                        None,
                        Some(&mut d3d_context),
                    )
                    .map_err(|err| format!("D3D11CreateDevice: {err}"))?;
                    let d3d_device = d3d_device
                        .ok_or_else(|| "D3D11CreateDevice returned no device".to_owned())?;
                    let d3d_context = d3d_context
                        .ok_or_else(|| "D3D11CreateDevice returned no context".to_owned())?;
                    let dxgi_device: IDXGIDevice = d3d_device
                        .cast()
                        .map_err(|err| format!("IDXGIDevice cast: {err}"))?;
                    let output1: IDXGIOutput1 = output
                        .cast()
                        .map_err(|err| format!("IDXGIOutput1 cast: {err}"))?;
                    let duplication = output1
                        .DuplicateOutput(&dxgi_device)
                        .map_err(|err| format!("DuplicateOutput: {err}"))?;
                    return Ok(Opened {
                        device: d3d_device,
                        context: d3d_context,
                        duplication,
                        place: desc.DesktopCoordinates,
                    });
                }
            }
        }
        Err("could not find a DXGI output for the monitor".to_owned())
    }

    unsafe fn copy_rect_bgra(
        d3d_device: &ID3D11Device,
        d3d_context: &ID3D11DeviceContext,
        source_texture: &ID3D11Texture2D,
        staging: &mut Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)>,
        rect: Rect,
        rotation: Rotation,
    ) -> Result<Option<NativeFrame>, String> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source_texture.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM
                && desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
            {
                return Err(format!("unsupported DXGI format {:?}", desc.Format));
            }
            let needs_new = !matches!(
                staging,
                Some((w, h, fmt, _))
                    if *w == desc.Width && *h == desc.Height && *fmt == desc.Format
            );
            if needs_new {
                let mut staging_desc = desc;
                staging_desc.BindFlags = 0;
                staging_desc.MiscFlags = 0;
                staging_desc.Usage = D3D11_USAGE_STAGING;
                staging_desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                let mut texture = None;
                d3d_device
                    .CreateTexture2D(&staging_desc, None, Some(&mut texture))
                    .map_err(|err| format!("CreateTexture2D: {err}"))?;
                let texture =
                    texture.ok_or_else(|| "CreateTexture2D returned no texture".to_owned())?;
                *staging = Some((desc.Width, desc.Height, desc.Format, texture));
            }
            let Some((_, _, _, staging_tex)) = staging.as_ref() else {
                return Ok(None);
            };
            let dst_res: ID3D11Resource = staging_tex
                .cast()
                .map_err(|err| format!("staging resource cast: {err}"))?;
            let src_res: ID3D11Resource = source_texture
                .cast()
                .map_err(|err| format!("source resource cast: {err}"))?;
            d3d_context.CopyResource(Some(&dst_res), Some(&src_res));

            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            d3d_context
                .Map(Some(&dst_res), 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|err| format!("Map staging texture: {err}"))?;
            let pitch = mapped.RowPitch as usize;
            let raw =
                slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * desc.Height as usize);
            let cropped = crop_rotated(raw, (desc.Width, desc.Height), pitch, rect, rotation)
                .and_then(|(w, h, data)| NativeFrame::from_raw(w, h, ColorOrder::Bgra, data));
            d3d_context.Unmap(Some(&dst_res), 0);
            Ok(cropped)
        }
    }

    fn duplicate(
        opened: &Opened,
        rect: Rect,
        stopping: &AtomicBool,
        slot: &Latest,
        generation: &mut u64,
    ) {
        let Opened {
            device,
            context,
            duplication,
            ..
        } = opened;
        let rotation = match unsafe { duplication.GetDesc() }.Rotation {
            DXGI_MODE_ROTATION_ROTATE90 => Rotation::Quarter,
            DXGI_MODE_ROTATION_ROTATE180 => Rotation::Half,
            DXGI_MODE_ROTATION_ROTATE270 => Rotation::ThreeQuarters,
            _ => Rotation::None,
        };

        let mut staging: Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)> = None;
        while !stopping.load(Ordering::SeqCst) {
            let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            let acquired = unsafe {
                duplication.AcquireNextFrame(ACQUIRE_TIMEOUT_MS, &mut frame_info, &mut resource)
            };
            match acquired {
                Ok(()) => {
                    let copy_result = if frame_info.LastPresentTime != 0 {
                        resource
                            .ok_or_else(|| "AcquireNextFrame gave no resource".to_owned())
                            .and_then(|res| {
                                res.cast::<ID3D11Texture2D>().map_err(|err| err.to_string())
                            })
                            .and_then(|tex| unsafe {
                                copy_rect_bgra(device, context, &tex, &mut staging, rect, rotation)
                            })
                    } else {
                        Ok(None)
                    };
                    let released = unsafe { duplication.ReleaseFrame() };
                    match copy_result {
                        Ok(Some(frame)) => {
                            *generation += 1;
                            *slot.lock().unwrap_or_else(|p| p.into_inner()) =
                                Some((*generation, Arc::new(frame)));
                        }
                        Ok(None) => {}
                        Err(err) => {
                            eprintln!("Grab-it: desktop duplication: {err}");
                            break;
                        }
                    }
                    if let Err(err) = released {
                        eprintln!("Grab-it: desktop duplication release: {err}");
                        break;
                    }
                }
                Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
                Err(err) => {
                    eprintln!("Grab-it: desktop duplication lost: {err}");
                    break;
                }
            }
        }
    }

    pub struct Duplication {
        latest: Latest,
        alive: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
        fallback: RegionSource,
        last_pointer: Option<(i32, i32)>,
        last_cursor_id: usize,
    }

    impl Duplication {
        pub fn open(info: &MonitorInfo, rect: Rect, show_cursor: bool) -> Result<Self, String> {
            let (mut source, opened) = Self::start(info, rect, show_cursor)?;
            let Ok(result) = opened.recv_timeout(OPEN_TIMEOUT) else {
                source.stop.store(true, Ordering::SeqCst);
                source.worker = None;
                return Err("desktop duplication did not open".to_owned());
            };
            result.map(|()| source)
        }

        pub fn open_when_ready(
            info: &MonitorInfo,
            rect: Rect,
            show_cursor: bool,
        ) -> Result<Self, String> {
            Self::start(info, rect, show_cursor).map(|(source, _)| source)
        }

        fn start(
            info: &MonitorInfo,
            rect: Rect,
            show_cursor: bool,
        ) -> Result<(Self, mpsc::Receiver<Result<(), String>>), String> {
            let fallback = RegionSource::open(info, rect, show_cursor)?;
            let monitor_id = fallback.monitor.id().map_err(|err| err.to_string())?;
            let center = POINT {
                x: info.x + (info.width as i32) / 2,
                y: info.y + (info.height as i32) / 2,
            };

            let latest: Latest = Arc::new(Mutex::new(None));
            let alive = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));
            let (ready, opened) = mpsc::channel::<Result<(), String>>();

            let slot = Arc::clone(&latest);
            let living = Arc::clone(&alive);
            let stopping = Arc::clone(&stop);
            let worker = thread::Builder::new()
                .name("grab-it-duplication".into())
                .spawn(move || {
                    let mut place = None;
                    let mut generation = 0;
                    keep_open(
                        &stopping,
                        REOPEN_EVERY,
                        || {
                            let h_monitor =
                                unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) };
                            match unsafe { open_duplication(h_monitor, monitor_id) } {
                                Ok(opened) => (*place.get_or_insert(opened.place) == opened.place)
                                    .then_some(opened),
                                Err(err) => {
                                    let _ = ready.send(Err(err));
                                    None
                                }
                            }
                        },
                        |opened| {
                            living.store(true, Ordering::SeqCst);
                            let _ = ready.send(Ok(()));
                            duplicate(&opened, rect, &stopping, &slot, &mut generation);
                            living.store(false, Ordering::SeqCst);
                            *slot.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        },
                    );
                })
                .map_err(|err| err.to_string())?;

            let source = Self {
                latest,
                alive,
                stop,
                worker: Some(worker),
                fallback,
                last_pointer: None,
                last_cursor_id: 0,
            };
            Ok((source, opened))
        }
    }

    impl FrameSource for Duplication {
        fn settle(&mut self, timeout: Duration) -> bool {
            let deadline = Instant::now() + timeout;
            loop {
                if !self.alive.load(Ordering::SeqCst) {
                    return false;
                }
                let has_frame = self
                    .latest
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .is_some();
                if has_frame {
                    return true;
                }
                if Instant::now() >= deadline {
                    return false;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }

        fn grab(&mut self) -> Result<Grabbed, String> {
            match self.grab_native(None)? {
                NativeGrab::Frame { frame, pointer, .. } => Ok(Grabbed {
                    image: frame.into_rgba(),
                    pointer,
                }),
                NativeGrab::Unchanged { .. } => {
                    unreachable!("grab_native(None) always returns a frame")
                }
            }
        }

        fn grab_native(&mut self, reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
            if !self.alive.load(Ordering::SeqCst) {
                return self.fallback.grab_native(None);
            }
            let snapshot = self
                .latest
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            let Some((generation, frame_arc)) = snapshot else {
                return self.fallback.grab_native(None);
            };
            let source = &mut self.fallback;
            let (origin, scale, rect, show) =
                (source.origin, source.scale, source.rect, source.show_cursor);
            let (pointer, cursor_id) = match source.pointer.as_mut() {
                Some(pointer) => {
                    let at = pointer
                        .position()
                        .map(|pos| pointer_in_frame(pos, origin, scale, rect));
                    (at, pointer.cursor_id())
                }
                None => (None, 0),
            };
            if reuse_generation == Some(generation)
                && (!show || (pointer == self.last_pointer && cursor_id == self.last_cursor_id))
            {
                return Ok(NativeGrab::Unchanged { pointer });
            }
            let mut frame = (*frame_arc).clone();
            if show && let (Some(ptr), Some(at)) = (source.pointer.as_mut(), pointer) {
                ptr.draw(&mut frame, at);
            }
            self.last_pointer = pointer;
            self.last_cursor_id = cursor_id;
            Ok(NativeGrab::Frame {
                frame,
                pointer,
                generation: Some(generation),
            })
        }
    }

    impl Drop for Duplication {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::{
        slice,
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use dispatch2::{DispatchQueue, DispatchQueueAttr};
    use objc2::{
        AllocAnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
    };
    use objc2_av_foundation::{
        AVCaptureConnection, AVCaptureOutput, AVCaptureScreenInput, AVCaptureSession,
        AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate,
    };
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_media::{CMSampleBuffer, CMTime};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
        CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
    };
    use objc2_foundation::{NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};

    use super::{FrameSource, Grabbed, NativeGrab, WholeDisplay, crop_rows_raw};
    use crate::{
        capture::Rect,
        pixel_format::{ColorOrder, NativeFrame},
        pointer::{Pointer, pointer_in_frame},
        screen::MonitorInfo,
        screencapturekit::{VideoStream, region_config, scale_pointer_to_frame},
    };

    const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);

    pub struct ScreenStream {
        stream: VideoStream,
        whole: WholeDisplay,
        monitor: xcap::Monitor,
        pointer: Pointer,
        origin: (i32, i32),
        scale: f64,
        rect: Rect,
    }

    impl ScreenStream {
        pub fn open(
            info: &MonitorInfo,
            rect: Rect,
            fps: u32,
            show_cursor: bool,
        ) -> Result<Self, String> {
            let monitors =
                xcap::Monitor::all().map_err(|err| format!("could not list monitors: {err}"))?;
            let monitor = monitors
                .into_iter()
                .nth(info.index)
                .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?;
            let display = monitor.id().map_err(|err| err.to_string())?;
            let region = region_config(info, rect)
                .ok_or_else(|| "the recorded area is off screen".to_owned())?;
            let stream = VideoStream::start(display, region, fps, show_cursor)?;
            Ok(Self {
                stream,
                whole: WholeDisplay::of(info, rect),
                monitor,
                pointer: Pointer,
                origin: (info.x, info.y),
                scale: super::desktop_scale(info),
                rect: region.clipped,
            })
        }
    }

    impl FrameSource for ScreenStream {
        fn stopped_by_user(&self) -> bool {
            self.stream.stopped_by_user()
        }

        fn grab(&mut self) -> Result<Grabbed, String> {
            match self.grab_native(None)? {
                NativeGrab::Frame { frame, pointer, .. } => Ok(Grabbed {
                    image: frame.into_rgba(),
                    pointer,
                }),
                NativeGrab::Unchanged { .. } => {
                    unreachable!("grab_native(None) always returns a frame")
                }
            }
        }

        fn grab_native(&mut self, reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
            self.whole.check(Instant::now(), || {
                crate::screen::monitor_size(&self.monitor)
            })?;
            let (generation, frame) = self.stream.latest()?;
            let pointer = self.pointer.position().map(|position| {
                let at = pointer_in_frame(position, self.origin, self.scale, self.rect);
                scale_pointer_to_frame(
                    at,
                    (self.rect.width, self.rect.height),
                    (frame.width, frame.height),
                )
            });
            if reuse_generation == Some(generation) {
                return Ok(NativeGrab::Unchanged { pointer });
            }
            Ok(NativeGrab::Frame {
                frame: (*frame).clone(),
                pointer,
                generation: Some(generation),
            })
        }
    }

    type Latest = Arc<Mutex<Option<(u64, Arc<NativeFrame>)>>>;

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "GrabItRecordingFrameDelegate"]
        #[ivars = Latest]
        struct FrameDelegate;

        unsafe impl NSObjectProtocol for FrameDelegate {}

        unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameDelegate {
            #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
            unsafe fn capture_output_did_output_sample_buffer_from_connection(
                &self,
                _output: &AVCaptureOutput,
                sample_buffer: &CMSampleBuffer,
                _connection: &AVCaptureConnection,
            ) {
                if let Some(frame) = unsafe { to_bgra_frame(sample_buffer) } {
                    let mut slot = self.ivars().lock().unwrap_or_else(|p| p.into_inner());
                    let next_gen = slot.as_ref().map_or(1, |(generation, _)| generation + 1);
                    *slot = Some((next_gen, Arc::new(frame)));
                }
            }
        }
    );

    impl FrameDelegate {
        fn new(latest: Latest) -> Retained<Self> {
            let this = Self::alloc().set_ivars(latest);
            unsafe { msg_send![super(this), init] }
        }
    }

    unsafe fn to_bgra_frame(sample_buffer: &CMSampleBuffer) -> Option<NativeFrame> {
        let pixels = unsafe { sample_buffer.image_buffer() }?;
        unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        let frame = unsafe { locked_to_bgra(&pixels) };
        unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        frame
    }

    unsafe fn locked_to_bgra(pixels: &CVPixelBuffer) -> Option<NativeFrame> {
        if CVPixelBufferGetPixelFormatType(pixels) != kCVPixelFormatType_32BGRA {
            return None;
        }
        let width = CVPixelBufferGetWidth(pixels);
        let height = CVPixelBufferGetHeight(pixels);
        let pitch = CVPixelBufferGetBytesPerRow(pixels);
        let base = CVPixelBufferGetBaseAddress(pixels);
        let row_bytes = width.checked_mul(4)?;
        if base.is_null() || width == 0 || height == 0 || pitch < row_bytes {
            return None;
        }
        let data = unsafe { slice::from_raw_parts(base.cast::<u8>(), pitch * height) };
        let whole = Rect {
            x: 0,
            y: 0,
            width: width as u32,
            height: height as u32,
        };
        let (w, h, packed) = crop_rows_raw(data, width as u32, height as u32, pitch, whole)?;
        NativeFrame::from_raw(w, h, ColorOrder::Bgra, packed)
    }

    pub struct ScreenInput {
        session: Retained<AVCaptureSession>,
        _input: Retained<AVCaptureScreenInput>,
        _output: Retained<AVCaptureVideoDataOutput>,
        _delegate: Retained<FrameDelegate>,
        whole: WholeDisplay,
        monitor: xcap::Monitor,
        latest: Latest,
        pointer: Pointer,
        origin: (i32, i32),
        scale: f64,
        rect: Rect,
    }

    impl ScreenInput {
        pub fn open(
            info: &MonitorInfo,
            rect: Rect,
            fps: u32,
            show_cursor: bool,
        ) -> Result<Self, String> {
            let monitors =
                xcap::Monitor::all().map_err(|err| format!("could not list monitors: {err}"))?;
            let monitor = monitors
                .into_iter()
                .nth(info.index)
                .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?;
            let display = monitor.id().map_err(|err| err.to_string())?;
            let scale = super::desktop_scale(info);
            let crop = CGRect {
                origin: CGPoint {
                    x: f64::from(rect.x) / scale,
                    y: f64::from(info.height)
                        - (f64::from(rect.y) + f64::from(rect.height)) / scale,
                },
                size: CGSize {
                    width: f64::from(rect.width) / scale,
                    height: f64::from(rect.height) / scale,
                },
            };
            let latest: Latest = Arc::new(Mutex::new(None));
            unsafe {
                let session = AVCaptureSession::new();
                let input =
                    AVCaptureScreenInput::initWithDisplayID(AVCaptureScreenInput::alloc(), display)
                        .ok_or("could not open the display for recording")?;
                input.setCropRect(crop);
                input.setCapturesCursor(show_cursor);
                input.setCapturesMouseClicks(false);
                input.setMinFrameDuration(CMTime::new(1, fps.max(1) as i32));
                if !session.canAddInput(&input) {
                    return Err("the recording session refused the display".to_owned());
                }
                session.addInput(&input);

                let output = AVCaptureVideoDataOutput::new();
                output.setAlwaysDiscardsLateVideoFrames(true);
                let key = NSString::from_str(&kCVPixelBufferPixelFormatTypeKey.to_string());
                let format = NSNumber::new_u32(kCVPixelFormatType_32BGRA);
                let settings: Retained<NSDictionary<NSString>> =
                    NSDictionary::from_slices::<NSString>(&[key.as_ref()], &[format.as_ref()]);
                output.setVideoSettings(Some(&settings));
                if !session.canAddOutput(&output) {
                    return Err("the recording session refused its output".to_owned());
                }
                session.addOutput(&output);

                let delegate = FrameDelegate::new(Arc::clone(&latest));
                let protocol =
                    ProtocolObject::<dyn AVCaptureVideoDataOutputSampleBufferDelegate>::from_ref(
                        &*delegate,
                    );
                let queue = DispatchQueue::new("grab-it-recording", DispatchQueueAttr::SERIAL);
                let queue: &DispatchQueue = queue.as_ref();
                let _: () = msg_send![&output, setSampleBufferDelegate: protocol, queue: queue];
                session.startRunning();

                let source = Self {
                    session,
                    _input: input,
                    _output: output,
                    _delegate: delegate,
                    whole: WholeDisplay::of(info, rect),
                    monitor,
                    latest,
                    pointer: Pointer,
                    origin: (info.x, info.y),
                    scale,
                    rect,
                };
                let deadline = Instant::now() + FIRST_FRAME_TIMEOUT;
                while source.latest_frame().is_none() {
                    if Instant::now() >= deadline {
                        return Err("the display sent no frames".to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(source)
            }
        }

        fn latest_frame(&self) -> Option<(u64, Arc<NativeFrame>)> {
            self.latest
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        }
    }

    impl FrameSource for ScreenInput {
        fn hides_pointer(&self) -> bool {
            false
        }

        fn grab(&mut self) -> Result<Grabbed, String> {
            match self.grab_native(None)? {
                NativeGrab::Frame { frame, pointer, .. } => Ok(Grabbed {
                    image: frame.into_rgba(),
                    pointer,
                }),
                NativeGrab::Unchanged { .. } => {
                    unreachable!("grab_native(None) always returns a frame")
                }
            }
        }

        fn grab_native(&mut self, reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
            self.whole.check(Instant::now(), || {
                crate::screen::monitor_size(&self.monitor)
            })?;
            let (generation, frame_arc) = self
                .latest_frame()
                .ok_or_else(|| "the display stopped sending frames".to_owned())?;
            let ratio = f64::from(frame_arc.width) / f64::from(self.rect.width.max(1));
            let pointer = self.pointer.position().map(|position| {
                let (x, y) = pointer_in_frame(position, self.origin, self.scale, self.rect);
                (
                    (f64::from(x) * ratio).round() as i32,
                    (f64::from(y) * ratio).round() as i32,
                )
            });
            if reuse_generation == Some(generation) {
                return Ok(NativeGrab::Unchanged { pointer });
            }
            Ok(NativeGrab::Frame {
                frame: (*frame_arc).clone(),
                pointer,
                generation: Some(generation),
            })
        }
    }

    impl Drop for ScreenInput {
        fn drop(&mut self) {
            unsafe { self.session.stopRunning() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Blind;

    impl FrameSource for Blind {
        fn grab(&mut self) -> Result<Grabbed, String> {
            Err("the screen is locked".into())
        }
    }

    struct Sighted;

    impl FrameSource for Sighted {
        fn grab(&mut self) -> Result<Grabbed, String> {
            Ok(Grabbed {
                image: RgbaImage::new(1, 1),
                pointer: None,
            })
        }
    }

    fn blind<R: FnMut() -> Reopened>(reopen: R) -> Lasting<R> {
        Lasting {
            source: Box::new(Blind),
            reopen,
            interruption: None,
        }
    }

    #[test]
    fn a_rotated_monitor_is_cropped_the_way_it_is_seen() {
        const WIDTH: usize = 3;
        const HEIGHT: usize = 4;
        const PITCH: usize = WIDTH * 4 + 8;
        let seen = |x: usize, y: usize| [x as u8, y as u8, 9, 255];
        for (rotation, (tex_w, tex_h)) in [
            (Rotation::None, (WIDTH, HEIGHT)),
            (Rotation::Quarter, (HEIGHT, WIDTH)),
            (Rotation::Half, (WIDTH, HEIGHT)),
            (Rotation::ThreeQuarters, (HEIGHT, WIDTH)),
        ] {
            let pitch = PITCH + 4;
            let mut raw = vec![0u8; pitch * tex_h];
            for y in 0..HEIGHT {
                for x in 0..WIDTH {
                    let (tex_x, tex_y) = match rotation {
                        Rotation::None => (x, y),
                        Rotation::Quarter => (y, WIDTH - 1 - x),
                        Rotation::Half => (WIDTH - 1 - x, HEIGHT - 1 - y),
                        Rotation::ThreeQuarters => (HEIGHT - 1 - y, x),
                    };
                    let at = tex_y * pitch + tex_x * 4;
                    raw[at..at + 4].copy_from_slice(&seen(x, y));
                }
            }
            let crop = |x, y, width, height| {
                let rect = Rect {
                    x,
                    y,
                    width,
                    height,
                };
                crop_rotated(&raw, (tex_w as u32, tex_h as u32), pitch, rect, rotation).unwrap()
            };
            let (width, height, whole) = crop(0, 0, WIDTH as u32, HEIGHT as u32);
            assert_eq!(
                (width, height),
                (WIDTH as u32, HEIGHT as u32),
                "{rotation:?}"
            );
            for (at, pixel) in whole.as_chunks::<4>().0.iter().enumerate() {
                assert_eq!(*pixel, seen(at % WIDTH, at / WIDTH), "{rotation:?}");
            }
            let (_, _, part) = crop(1, 2, 2, 1);
            assert_eq!(part, [seen(1, 2), seen(2, 2)].concat(), "{rotation:?}");
        }
    }

    #[test]
    fn a_lost_screen_is_reopened_after_a_moment() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut tries = 0;
        let mut source = blind(|| {
            tries += 1;
            if tries < 3 {
                Reopened::NotYet
            } else {
                Reopened::Source(Box::new(Sighted))
            }
        });
        for secs in 0..6 {
            assert!(source.grab().is_err());
            assert!(source.interrupted_at(at(secs)));
        }
        assert!(source.grab().is_err());
        assert!(source.interrupted_at(at(6)));
        assert!(source.grab().is_ok());
        assert!(source.interruption.is_none());
        assert_eq!(tries, 3);
    }

    #[test]
    fn a_screen_that_stays_locked_or_a_monitor_that_is_gone_ends_the_recording() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut locked = blind(|| Reopened::NotYet);
        assert!((0..60).all(|secs| locked.interrupted_at(at(secs))));
        assert!(!locked.interrupted_at(at(60)));

        let mut unplugged = blind(|| Reopened::MonitorGone);
        let ended = (0..60).find(|secs| !unplugged.interrupted_at(at(*secs)));
        assert_eq!(ended, Some(12));
    }

    #[test]
    fn a_lost_duplication_is_opened_again_until_the_recording_stops() {
        let stopping = AtomicBool::new(false);
        let mut tries = 0;
        let mut ran = Vec::new();
        keep_open(
            &stopping,
            Duration::ZERO,
            || {
                tries += 1;
                let locked = (2..5).contains(&tries);
                (!locked).then_some(tries)
            },
            |opened| {
                ran.push(opened);
                stopping.store(ran.len() == 3, Ordering::SeqCst);
            },
        );
        assert_eq!(ran, [1, 5, 6]);

        keep_open(&stopping, REOPEN_EVERY, || Some(()), |()| panic!("stopped"));
    }

    #[test]
    fn a_screen_the_user_stopped_sharing_is_not_opened_again() {
        struct Withdrawn;
        impl FrameSource for Withdrawn {
            fn grab(&mut self) -> Result<Grabbed, String> {
                Err("the stream was stopped by the user".into())
            }

            fn stopped_by_user(&self) -> bool {
                true
            }
        }
        let mut source = Lasting {
            source: Box::new(Withdrawn),
            reopen: || panic!("sharing was stopped"),
            interruption: None,
        };
        assert!(source.grab().is_err());
        assert!(!source.interrupted());
        assert!(source.stopped_by_user());
    }

    #[test]
    fn a_whole_display_that_changes_size_is_not_recorded_in_part() {
        let rect = |x, width, height| Rect {
            x,
            y: 0,
            width,
            height,
        };
        let start = Instant::now();
        let at = |millis| start + Duration::from_millis(millis);
        let (small, large) = ((1920, 1080), (3840, 2160));

        let mut whole = WholeDisplay::new(rect(0, 1920, 1080), small, 1.0);
        assert!(whole.check(at(0), || Some(small)).is_ok());
        assert!(whole.check(at(500), || panic!("asked too often")).is_ok());
        assert!(whole.check(at(1000), || Some(large)).is_err());
        assert!(whole.check(at(1500), || panic!("asked too often")).is_err());
        assert!(whole.check(at(2000), || None).is_err());
        assert!(whole.check(at(3000), || Some(small)).is_ok());

        let mut retina = WholeDisplay::new(rect(0, 3024, 1964), (1512, 982), 2.0);
        assert!(retina.check(at(0), || Some((1800, 1169))).is_err());

        for part in [rect(10, 1910, 1080), rect(0, 1920, 1000)] {
            let mut region = WholeDisplay::new(part, small, 1.0);
            assert!(region.check(at(0), || Some(large)).is_ok());
        }
    }

    #[test]
    fn only_the_same_monitor_in_the_same_place_is_reopened() {
        let monitor = MonitorInfo {
            index: 1,
            name: "Display".into(),
            x: 1920,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: false,
        };
        let first = MonitorInfo {
            index: 0,
            x: 0,
            is_primary: true,
            ..monitor.clone()
        };
        let alone = MonitorInfo {
            index: 0,
            ..monitor.clone()
        };
        assert_eq!(
            same_monitor(&[first.clone(), monitor.clone()], &monitor),
            Some(monitor.clone())
        );
        assert_eq!(
            same_monitor(std::slice::from_ref(&alone), &monitor),
            Some(alone)
        );
        assert_eq!(same_monitor(&[first], &monitor), None);
        assert_eq!(same_monitor(&[], &monitor), None);
    }

    use image::Rgba;

    #[test]
    fn rows_with_padding_are_cropped_to_the_area() {
        let pitch = 16;
        let mut raw = vec![0u8; pitch * 2];
        for y in 0..2 {
            for x in 0..3 {
                let at = y * pitch + x * 4;
                raw[at..at + 4].copy_from_slice(&[x as u8, y as u8, 7, 255]);
            }
        }
        let rect = Rect {
            x: 1,
            y: 0,
            width: 2,
            height: 2,
        };
        let image = crop_rows(&raw, 3, 2, pitch, rect).unwrap();
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.get_pixel(0, 0), &Rgba([1, 0, 7, 255]));
        assert_eq!(image.get_pixel(1, 1), &Rgba([2, 1, 7, 255]));
        let wide = Rect {
            x: 2,
            y: 1,
            width: 10,
            height: 10,
        };
        assert_eq!(
            crop_rows(&raw, 3, 2, pitch, wide).unwrap().dimensions(),
            (1, 1)
        );
        let off = Rect {
            x: 5,
            y: 0,
            width: 1,
            height: 1,
        };
        assert!(crop_rows(&raw, 3, 2, pitch, off).is_none());
        assert!(crop_rows(&raw[..20], 3, 2, pitch, rect).is_none());
    }

    #[test]
    fn tightly_packed_full_frame_uses_fast_copy_path() {
        let raw: Vec<u8> = (0u8..48).collect();
        let whole = Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 3,
        };
        let (w, h, out) = crop_rows_raw(&raw, 4, 3, 16, whole).unwrap();
        assert_eq!((w, h), (4, 3));
        assert_eq!(out, raw);
    }
}
