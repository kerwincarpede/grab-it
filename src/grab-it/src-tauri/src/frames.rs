//! Grabbing a recording's frames fast enough for 60 fps, per platform.
//!
//! - **X11**: reads only the recorded area through MIT-SHM into a reused
//!   shared-memory segment, as native BGRA when the display uses a 32-bit
//!   LSB-first BGRX visual. Without MIT-SHM it uses `GetImage` over a reused
//!   `x11rb` connection, then `xcap::Monitor::capture_region`. The pointer is
//!   drawn in native pixel order from the XFixes cursor image.
//! - **Windows**: grabs frames straight from DXGI desktop duplication in
//!   native BGRA (reusing one staging texture and cropping only the recorded
//!   area, with GDI fallback), and draws the pointer with `GetCursorInfo` and
//!   `DrawIconEx` directly on BGRA scanlines.
//! - **macOS**: ScreenCaptureKit's `SCStream` (macOS 12.3+) captures only
//!   the area, honours `showsCursor` and keeps its pixels in native BGRA.
//!   Older macOS, or a stream that cannot start, falls back to Grab-it's own
//!   `AVCaptureScreenInput` session cropped to the area, also in native BGRA,
//!   which draws the pointer when `capturesCursor` is set.
//!
//! Each frame also says where the pointer was, for the `.cursor.json`
//! sidecar (see record.rs), whether or not it is drawn.

use image::RgbaImage;

use crate::{
    capture::Rect,
    pixel_format::NativeFrame,
    pointer::{Pointer, pointer_in_frame},
    screen::MonitorInfo,
};

/// One frame of the recorded area, at its own size, as RGBA.
pub struct Grabbed {
    pub image: RgbaImage,
    /// Where the pointer's hot spot was, in the frame's pixels from its
    /// top-left corner. It may lie outside the frame. `None` when the
    /// platform could not say.
    pub pointer: Option<(i32, i32)>,
}

/// Result of grabbing a frame in the capture backend's native pixel format
/// (`BGRA` or `RGBA`) for MP4 recording.
pub enum NativeGrab {
    /// A new or updated frame in its native 32-bit pixel layout.
    Frame {
        frame: NativeFrame,
        /// Where the pointer's hot spot was, in the frame's pixels from its
        /// top-left corner.
        pointer: Option<(i32, i32)>,
        /// Monotonic revision of the underlying captured screen frame when the
        /// backend can report unchanged frames without re-copying.
        generation: Option<u64>,
    },
    /// The captured pixels (and drawn cursor, if any) are unchanged from the
    /// requested `reuse_generation`, so the caller can reuse its previously
    /// converted YUV buffer directly. Only the Windows and macOS sources
    /// track revisions.
    #[cfg_attr(
        not(any(target_os = "windows", target_os = "macos", test)),
        allow(dead_code)
    )]
    Unchanged { pointer: Option<(i32, i32)> },
}

/// Grabs frames of one area of one monitor.
pub trait FrameSource {
    fn grab(&mut self) -> Result<Grabbed, String>;
    /// Grabs one frame in the source's native 32-bit pixel layout (`BGRA` on
    /// platforms that capture BGRA, skipping CPU BGRA→RGBA channel swaps).
    /// When `reuse_generation` is `Some(gen)` and the underlying frame has not
    /// changed since `gen`, backends that track revisions may return
    /// [`NativeGrab::Unchanged`].
    fn grab_native(&mut self, _reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
        let Grabbed { image, pointer } = self.grab()?;
        Ok(NativeGrab::Frame {
            frame: NativeFrame::from_rgba(image),
            pointer,
            generation: None,
        })
    }
    /// Waits up to `timeout` until `grab` gives this source's own frames
    /// rather than a fallback reader's, and says whether it does. Scroll
    /// capture needs every frame it joins from one reader.
    fn settle(&mut self, _timeout: std::time::Duration) -> bool {
        true
    }
    /// Whether frames leave the pointer out when the source was opened
    /// without it. Scroll capture parks the pointer over the area, so a
    /// reader that draws it anyway would bake it into the saved image.
    fn hides_pointer(&self) -> bool {
        true
    }
}

/// Opens the fastest way this platform has to grab `rect` of `monitor`.
/// `rect` is in the pixels of the monitor's image. `fps` is the most
/// frames a second that will be asked for.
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

/// Opens [`RegionSource`] (X11 `GetImage`, then xcap) directly, used by
/// benchmarks to compare against the X11 MIT-SHM path on the same display.
#[cfg(all(feature = "bench", target_os = "linux"))]
pub fn open_without_shm(
    monitor: &MonitorInfo,
    rect: Rect,
    show_cursor: bool,
) -> Result<Box<dyn FrameSource>, String> {
    Ok(Box::new(RegionSource::open(monitor, rect, show_cursor)?))
}

/// Opens a synchronous screen reader, with no cached video frames. Use after
/// hiding capture controls when the next image must reflect that hide.
/// Unlike `open`, every `grab` requests a new screen image from the OS.
pub fn open_synchronous(monitor: &MonitorInfo, rect: Rect) -> Result<Box<dyn FrameSource>, String> {
    #[cfg(target_os = "linux")]
    if crate::x11_shm::should_use()
        && let Ok(source) = x11::ShmSource::open(monitor, rect, false)
    {
        return Ok(Box::new(source));
    }
    Ok(Box::new(RegionSource::open(monitor, rect, false)?))
}

/// Copies `rect` out of a 4-byte-per-pixel image of `width` × `height` whose
/// rows are `pitch` bytes apart, as GPU buffers often are. Returns the clipped
/// `(width, height, tightly_packed_bytes)`, or `None` when `rect` is outside
/// the image or `raw` is too short.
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

/// Copies `rect` out of an RGBA image of `width` × `height` whose rows are
/// `pitch` bytes apart, as GPU buffers often are. `None` when `rect` is
/// outside the image or `raw` is too short.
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

/// Persistent X11 `GetImage` reader delivering native BGRA frames without
/// per-frame reconnects or BGRX→RGBA swapping.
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

/// Grabs the area one frame at a time: X11 (native BGRA via `x11rb`, falling
/// back to `xcap`), and elsewhere when the faster way could not start.
struct RegionSource {
    monitor: xcap::Monitor,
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
        let monitors =
            xcap::Monitor::all().map_err(|err| format!("could not list monitors: {err}"))?;
        let monitor = monitors
            .into_iter()
            .nth(info.index)
            .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?;
        Ok(Self {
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

    /// Uses `SCScreenshotManager` on macOS 14+ to capture only the region;
    /// falls back to grabbing the whole monitor with xcap and cropping, as
    /// xcap's macOS regions are in points.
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

/// Image pixels per desktop unit.
fn desktop_scale(info: &MonitorInfo) -> f64 {
    if cfg!(target_os = "macos") && info.scale_factor.is_finite() && info.scale_factor > 0.0 {
        info.scale_factor
    } else {
        1.0
    }
}

/// Linux X11: reads only the recorded region into a reusable MIT-SHM segment,
/// falling back to xcap if MIT-SHM fails mid-recording while the region is
/// still in bounds.
#[cfg(target_os = "linux")]
mod x11 {
    use super::{FrameSource, Grabbed, NativeGrab, desktop_scale};
    use crate::{
        capture::Rect,
        pixel_format::NativeFrame,
        pointer::{Pointer, pointer_in_frame},
        screen::MonitorInfo,
        x11_shm::{X11ShmCapturer, capture_rect_in_root},
    };

    pub struct ShmSource {
        capturer: X11ShmCapturer,
        output_id: u32,
        /// Monitor-relative rectangle being recorded, in monitor image pixels.
        rect: Rect,
        /// Monitor origin in X11 root-window pixels.
        monitor_origin: (i32, i32),
        /// Capture rectangle in X11 root-window pixels.
        root_rect: Rect,
        scale: f64,
        show_cursor: bool,
        pointer: Option<Pointer>,
        /// Fallback xcap monitor handle if MIT-SHM fails mid-recording.
        fallback_monitor: xcap::Monitor,
        use_fallback: bool,
    }

    impl ShmSource {
        pub fn open(info: &MonitorInfo, rect: Rect, show_cursor: bool) -> Result<Self, String> {
            if rect.x < 0 || rect.y < 0 || rect.width == 0 || rect.height == 0 {
                return Err("the recorded area is off screen".to_owned());
            }
            let monitors =
                xcap::Monitor::all().map_err(|err| format!("could not list monitors: {err}"))?;
            let fallback_monitor = monitors
                .into_iter()
                .nth(info.index)
                .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?;
            let output_id = fallback_monitor
                .id()
                .map_err(|err| format!("could not read monitor id: {err}"))?;

            let mut capturer = X11ShmCapturer::connect()?;
            let monitor_rect = capturer.monitor_rect(output_id)?;
            let root_size = capturer.root_size()?;
            let root_rect = capture_rect_in_root(monitor_rect, rect, root_size)?;
            // Allocate and attach the SHM segment up front so any remote X11
            // or permission failure falls back to xcap before recording starts.
            capturer.prepare_for(root_rect.width, root_rect.height)?;
            capturer.subscribe_randr_changes();

            Ok(Self {
                capturer,
                output_id,
                rect,
                monitor_origin: (monitor_rect.x, monitor_rect.y),
                root_rect,
                scale: desktop_scale(info),
                show_cursor,
                pointer: Pointer::open(),
                fallback_monitor,
                use_fallback: false,
            })
        }

        fn grab_fallback(&self) -> Result<NativeFrame, String> {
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

        fn grab_frame(&mut self) -> Result<NativeFrame, String> {
            if self.use_fallback {
                return self.grab_fallback();
            }
            if self.capturer.take_randr_change() {
                self.refresh_bounds()?;
            }
            match self.capturer.capture_root_rect_native(self.root_rect) {
                Ok(frame) => Ok(frame),
                Err(err) => self.recover_or_fallback(err),
            }
        }

        fn refresh_bounds(&mut self) -> Result<(), String> {
            let monitor_rect = self.capturer.monitor_rect(self.output_id)?;
            let root_size = self.capturer.root_size()?;
            let updated = capture_rect_in_root(monitor_rect, self.rect, root_size)?;
            self.monitor_origin = (monitor_rect.x, monitor_rect.y);
            self.root_rect = updated;
            Ok(())
        }

        /// Distinguishes a resolution shrink or unplugged monitor (which ends
        /// the recording cleanly) from a monitor move (which updates the root
        /// offset and retries) or an SHM error (which falls back to xcap).
        fn recover_or_fallback(&mut self, initial_err: String) -> Result<NativeFrame, String> {
            if let (Ok(monitor_rect), Ok(root_size)) = (
                self.capturer.monitor_rect(self.output_id),
                self.capturer.root_size(),
            ) {
                let updated = capture_rect_in_root(monitor_rect, self.rect, root_size)?;
                if updated != self.root_rect {
                    self.monitor_origin = (monitor_rect.x, monitor_rect.y);
                    self.root_rect = updated;
                    if let Ok(frame) = self.capturer.capture_root_rect_native(self.root_rect) {
                        return Ok(frame);
                    }
                }
            } else if let Ok(monitors) = self.capturer.randr_monitors()
                && crate::x11_shm::resolve_monitor_rect(&monitors, self.output_id).is_none()
            {
                return Err("the monitor is no longer connected".to_owned());
            }

            eprintln!("Grab-it: switching recording to xcap after MIT-SHM error: {initial_err}");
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

        fn grab_native(&mut self, _reuse_generation: Option<u64>) -> Result<NativeGrab, String> {
            let mut frame = self.grab_frame()?;
            let (origin, scale, rect, show) =
                (self.monitor_origin, self.scale, self.rect, self.show_cursor);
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
}

/// Windows: native BGRA DXGI desktop duplication, reusing one staging texture
/// and cropping only the recorded area without CPU BGRA→RGBA swapping.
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
            Foundation::{HMODULE, POINT},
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

    use super::{FrameSource, Grabbed, NativeGrab, RegionSource, crop_rows_raw};
    use crate::{
        capture::Rect,
        pixel_format::{ColorOrder, NativeFrame},
        pointer::pointer_in_frame,
        screen::MonitorInfo,
    };

    /// How long `AcquireNextFrame` waits before checking `stop`.
    const ACQUIRE_TIMEOUT_MS: u32 = 50;
    /// How long opening a monitor's duplication may take.
    const OPEN_TIMEOUT: Duration = Duration::from_secs(5);

    type Latest = Arc<Mutex<Option<(u64, Arc<NativeFrame>)>>>;

    /// Finds the DXGI adapter and output for `h_monitor` (or matching
    /// `monitor_id` if `h_monitor` is invalid) and opens desktop duplication.
    unsafe fn open_duplication(
        h_monitor: HMONITOR,
        monitor_id: u32,
    ) -> Result<(ID3D11Device, ID3D11DeviceContext, IDXGIOutputDuplication), String> {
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
                    return Ok((d3d_device, d3d_context, duplication));
                }
            }
        }
        Err("could not find a DXGI output for the monitor".to_owned())
    }

    /// Copies the recorded `rect` from `source_texture` into a tightly packed
    /// BGRA [`NativeFrame`], reusing `staging` across frames.
    unsafe fn copy_rect_bgra(
        d3d_device: &ID3D11Device,
        d3d_context: &ID3D11DeviceContext,
        source_texture: &ID3D11Texture2D,
        staging: &mut Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)>,
        rect: Rect,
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
            let cropped = crop_rows_raw(raw, desc.Width, desc.Height, pitch, rect)
                .and_then(|(w, h, data)| NativeFrame::from_raw(w, h, ColorOrder::Bgra, data));
            d3d_context.Unmap(Some(&dst_res), 0);
            Ok(cropped)
        }
    }

    pub struct Duplication {
        latest: Latest,
        alive: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
        /// Grabs frames until duplication has sent one, and places the pointer.
        fallback: RegionSource,
        /// Last cursor state drawn onto a reused frame, for static-frame reuse.
        last_pointer: Option<(i32, i32)>,
        last_cursor_id: usize,
    }

    impl Duplication {
        pub fn open(info: &MonitorInfo, rect: Rect, show_cursor: bool) -> Result<Self, String> {
            let fallback = RegionSource::open(info, rect, show_cursor)?;
            let monitor_id = fallback.monitor.id().map_err(|err| err.to_string())?;
            let center = POINT {
                x: info.x + (info.width as i32) / 2,
                y: info.y + (info.height as i32) / 2,
            };
            let h_monitor_raw =
                unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) }.0 as usize;

            let latest: Latest = Arc::new(Mutex::new(None));
            let alive = Arc::new(AtomicBool::new(true));
            let stop = Arc::new(AtomicBool::new(false));
            let (ready, opened) = mpsc::channel::<Result<(), String>>();

            let slot = Arc::clone(&latest);
            let living = Arc::clone(&alive);
            let stopping = Arc::clone(&stop);
            let worker = thread::Builder::new()
                .name("grab-it-duplication".into())
                .spawn(move || {
                    let h_monitor = HMONITOR(h_monitor_raw as *mut std::ffi::c_void);
                    let opened_dupl = unsafe { open_duplication(h_monitor, monitor_id) };
                    let (d3d_device, d3d_context, duplication) = match opened_dupl {
                        Ok(dupl) => dupl,
                        Err(err) => {
                            living.store(false, Ordering::SeqCst);
                            let _ = ready.send(Err(err));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(()));

                    let mut staging: Option<(u32, u32, DXGI_FORMAT, ID3D11Texture2D)> = None;
                    let mut generation: u64 = 0;
                    while !stopping.load(Ordering::SeqCst) {
                        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
                        let mut resource: Option<IDXGIResource> = None;
                        let acquired = unsafe {
                            duplication.AcquireNextFrame(
                                ACQUIRE_TIMEOUT_MS,
                                &mut frame_info,
                                &mut resource,
                            )
                        };
                        match acquired {
                            Ok(()) => {
                                let copy_result = if frame_info.LastPresentTime != 0 {
                                    resource
                                        .ok_or_else(|| {
                                            "AcquireNextFrame gave no resource".to_owned()
                                        })
                                        .and_then(|res| {
                                            res.cast::<ID3D11Texture2D>()
                                                .map_err(|err| err.to_string())
                                        })
                                        .and_then(|tex| unsafe {
                                            copy_rect_bgra(
                                                &d3d_device,
                                                &d3d_context,
                                                &tex,
                                                &mut staging,
                                                rect,
                                            )
                                        })
                                } else {
                                    Ok(None)
                                };
                                let released = unsafe { duplication.ReleaseFrame() };
                                match copy_result {
                                    Ok(Some(frame)) => {
                                        generation += 1;
                                        *slot.lock().unwrap_or_else(|p| p.into_inner()) =
                                            Some((generation, Arc::new(frame)));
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
                    living.store(false, Ordering::SeqCst);
                    *slot.lock().unwrap_or_else(|p| p.into_inner()) = None;
                })
                .map_err(|err| err.to_string())?;

            let Ok(result) = opened.recv_timeout(OPEN_TIMEOUT) else {
                // A duplication that opens after this gives up would hold the
                // output until the app quits: have it close at once.
                stop.store(true, Ordering::SeqCst);
                return Err("desktop duplication did not open".to_owned());
            };
            result?;

            Ok(Self {
                latest,
                alive,
                stop,
                worker: Some(worker),
                fallback,
                last_pointer: None,
                last_cursor_id: 0,
            })
        }
    }

    impl FrameSource for Duplication {
        /// Duplication sends its first frame only once the screen changes;
        /// until then grabs come from GDI.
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
            // A lost duplication (a full-screen app, a UAC prompt, the lock
            // screen) sends nothing more: GDI takes over for the rest.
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

/// macOS: ScreenCaptureKit `SCStream` (12.3+) and the `AVCaptureScreenInput`
/// fallback, both cropped to the area and kept in native BGRA without CPU
/// channel swapping.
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

    use super::{FrameSource, Grabbed, NativeGrab, crop_rows_raw};
    use crate::{
        capture::Rect,
        pixel_format::{ColorOrder, NativeFrame},
        pointer::{Pointer, pointer_in_frame},
        screen::MonitorInfo,
        screencapturekit::{VideoStream, region_config, scale_pointer_to_frame},
    };

    /// How long the AVFoundation fallback gets to send its first frame.
    const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);

    /// ScreenCaptureKit video recording (`SCStream`, macOS 12.3+).
    pub struct ScreenStream {
        stream: VideoStream,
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
            let display = monitors
                .get(info.index)
                .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?
                .id()
                .map_err(|err| err.to_string())?;
            let region = region_config(info, rect)
                .ok_or_else(|| "the recorded area is off screen".to_owned())?;
            let stream = VideoStream::start(display, region, fps, show_cursor)?;
            Ok(Self {
                stream,
                pointer: Pointer,
                origin: (info.x, info.y),
                scale: super::desktop_scale(info),
                rect: region.clipped,
            })
        }
    }

    impl FrameSource for ScreenStream {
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

    /// The sample's native BGRA pixels packed tightly without channel swapping.
    unsafe fn to_bgra_frame(sample_buffer: &CMSampleBuffer) -> Option<NativeFrame> {
        let pixels = unsafe { sample_buffer.image_buffer() }?;
        unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        let frame = unsafe { locked_to_bgra(&pixels) };
        unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        frame
    }

    /// Copies a locked `32BGRA` pixel buffer directly into a tightly packed
    /// BGRA [`NativeFrame`] with no R↔B swap.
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
            let display = monitors
                .get(info.index)
                .ok_or_else(|| format!("monitor {} is no longer connected", info.index + 1))?
                .id()
                .map_err(|err| err.to_string())?;
            let scale = super::desktop_scale(info);
            // In points, from the display's bottom-left corner.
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
        /// AVCaptureScreenInput draws the pointer into some frames even with
        /// `capturesCursor` off: a live scroll capture showed it in the
        /// saved image every few steps, though the setter runs before the
        /// input joins the session. Recordings are not checked here.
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
            let (generation, frame_arc) = self
                .latest_frame()
                .ok_or_else(|| "the display stopped sending frames".to_owned())?;
            // The session picks the frames' size; the pointer follows it.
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
    use image::Rgba;

    #[test]
    fn rows_with_padding_are_cropped_to_the_area() {
        // 3×2 pixels, each row padded to 16 bytes as a GPU might.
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
        // Clipped to the image; nothing at all left is None.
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
        // A short buffer is refused rather than read past.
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
