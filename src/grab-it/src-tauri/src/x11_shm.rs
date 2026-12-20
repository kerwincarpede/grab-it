//! Fast X11 screen and region capture through the MIT-SHM extension.
//!
//! Instead of copying full uncompressed frames over the X11 Unix socket on
//! every grab (`xcb_get_image` in xcap), this keeps an X11 connection and a
//! reusable shared-memory segment that Xorg writes pixels into directly.
//!
//! Callers fall back to xcap whenever running on Wayland, when MIT-SHM is
//! unavailable, when the display is not a local Unix socket (such as over
//! `ssh -X` forwarding), when allocation fails, or when
//! `GRAB_IT_DISABLE_X11_SHM` is set.

use std::{
    ffi::{OsStr, OsString},
    os::fd::AsRawFd,
    ptr::{self, NonNull},
    sync::Mutex,
};

use image::RgbaImage;
use x11rb::{
    connection::{Connection as _, RequestConnection as _},
    protocol::{
        Event,
        randr::{self, ConnectionExt as _},
        shm::{self, ConnectionExt as _},
        xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Visualid},
    },
    rust_connection::RustConnection,
};

use crate::{
    capture::Rect,
    pixel_format::{ColorOrder, NativeFrame},
};

/// Setting this environment variable (to anything other than empty, `0`, or
/// `false`) skips MIT-SHM so Linux X11 captures fall back to xcap.
pub const DISABLE_SHM_ENV: &str = "GRAB_IT_DISABLE_X11_SHM";

/// Byte order of pixels returned by `ShmGetImage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteOrder {
    LsbFirst,
    MsbFirst,
}

/// Pixel format description for an X11 `ZPixmap` buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelLayout {
    pub bits_per_pixel: u8,
    pub scanline_pad: u8,
    pub byte_order: ByteOrder,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
}

/// One active RandR monitor and the X11 output ids attached to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RandrMonitor {
    pub rect: Rect,
    pub outputs: Vec<u32>,
}

/// Whether MIT-SHM should be attempted in this session.
///
/// Returns `false` on Wayland (even when XWayland exposes `DISPLAY`) or when
/// disabled via [`DISABLE_SHM_ENV`].
pub fn should_use() -> bool {
    !is_wayland_env(
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        std::env::var_os("XDG_SESSION_TYPE").as_deref(),
    ) && !is_disabled_value(std::env::var_os(DISABLE_SHM_ENV).as_deref())
}

/// True when `display` (a `DISPLAY` value) reaches the X server over a local
/// Unix socket that `socket_exists` finds, the only transport that can share
/// memory. `ssh -X` sets `localhost:10.0`, a TCP relay that drops the file
/// descriptors MIT-SHM 1.2 sends, which x11rb treats as a fatal assert.
fn is_local_display(display: Option<&str>, socket_exists: impl Fn(&str) -> bool) -> bool {
    let Some(parsed) = display.and_then(|name| {
        x11rb::reexports::x11rb_protocol::parse_display::parse_display_with_file_exists_callback(
            name,
            &socket_exists,
        )
        .ok()
    }) else {
        return false;
    };
    (parsed.host.is_empty() || parsed.host == "unix")
        && parsed
            .protocol
            .as_deref()
            .is_none_or(|protocol| protocol == "unix")
        && socket_exists(&format!("/tmp/.X11-unix/X{}", parsed.display))
}

fn is_wayland_env(wayland_display: Option<&OsStr>, session_type: Option<&OsStr>) -> bool {
    let has_wayland_display = wayland_display.is_some_and(|value| !value.is_empty());
    let is_wayland_session = session_type
        .and_then(|value| value.to_str())
        .is_some_and(|value| value.eq_ignore_ascii_case("wayland"));
    has_wayland_display || is_wayland_session
}

fn is_disabled_value(value: Option<&OsStr>) -> bool {
    let Some(value) = value else {
        return false;
    };
    if value.is_empty() {
        return false;
    }
    match value.to_str() {
        Some(text) => {
            let trimmed = text.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        }
        None => true,
    }
}

/// Computes the byte stride of one `ZPixmap` scanline, padded to `scanline_pad`
/// bits as specified by the X11 core protocol.
pub fn row_stride(width: u32, bits_per_pixel: u8, scanline_pad: u8) -> Option<usize> {
    if width == 0 || !matches!(bits_per_pixel, 8 | 16 | 24 | 32) {
        return None;
    }
    if !matches!(scanline_pad, 8 | 16 | 32) {
        return None;
    }
    let bits_per_row = (width as usize).checked_mul(usize::from(bits_per_pixel))?;
    let pad = usize::from(scanline_pad);
    let padded_bits = bits_per_row.checked_add(pad - 1)? / pad * pad;
    Some(padded_bits / 8)
}

/// Total shared-memory bytes needed to receive a `width` × `height` `ZPixmap`.
///
/// Rejects sizes that overflow `u32`, since MIT-SHM `CreateSegment` takes a
/// 32-bit byte count.
pub fn required_shm_bytes(
    width: u32,
    height: u32,
    bits_per_pixel: u8,
    scanline_pad: u8,
) -> Option<usize> {
    if height == 0 {
        return None;
    }
    let stride = row_stride(width, bits_per_pixel, scanline_pad)?;
    let total = stride.checked_mul(height as usize)?;
    if total == 0 || total > u32::MAX as usize {
        return None;
    }
    Some(total)
}

/// Finds the physical X11 root-window rectangle of the RandR monitor owning
/// `output_id`.
pub fn resolve_monitor_rect(monitors: &[RandrMonitor], output_id: u32) -> Option<Rect> {
    monitors
        .iter()
        .find(|monitor| monitor.outputs.contains(&output_id))
        .map(|monitor| monitor.rect)
}

/// Translates a monitor-relative `region` into root-window coordinates and
/// validates that it fits inside both `monitor` and `root_size` as well as X11
/// `i16`/`u16` protocol limits.
pub fn capture_rect_in_root(
    monitor: Rect,
    region: Rect,
    root_size: (u32, u32),
) -> Result<Rect, String> {
    if region.x < 0 || region.y < 0 || region.width == 0 || region.height == 0 {
        return Err("the capture area is empty or off screen".to_owned());
    }
    let reg_right = i64::from(region.x) + i64::from(region.width);
    let reg_bottom = i64::from(region.y) + i64::from(region.height);
    if reg_right > i64::from(monitor.width) || reg_bottom > i64::from(monitor.height) {
        return Err(format!(
            "capture area ({}, {}, {}x{}) is outside monitor bounds ({}x{})",
            region.x, region.y, region.width, region.height, monitor.width, monitor.height
        ));
    }
    let root_x = i64::from(monitor.x) + i64::from(region.x);
    let root_y = i64::from(monitor.y) + i64::from(region.y);
    let root_right = root_x + i64::from(region.width);
    let root_bottom = root_y + i64::from(region.height);
    if root_x < 0
        || root_y < 0
        || root_right > i64::from(root_size.0)
        || root_bottom > i64::from(root_size.1)
    {
        return Err(format!(
            "capture area ({root_x}, {root_y}, {}x{}) is outside root bounds ({}x{})",
            region.width, region.height, root_size.0, root_size.1
        ));
    }
    if i16::try_from(root_x).is_err()
        || i16::try_from(root_y).is_err()
        || u16::try_from(region.width).is_err()
        || u16::try_from(region.height).is_err()
    {
        return Err("capture area exceeds X11 coordinate limits".to_owned());
    }
    Ok(Rect {
        x: root_x as i32,
        y: root_y as i32,
        width: region.width,
        height: region.height,
    })
}

/// Validates a full-monitor rectangle against the live X11 root window size.
pub fn monitor_rect_in_root(monitor: Rect, root_size: (u32, u32)) -> Result<Rect, String> {
    capture_rect_in_root(
        monitor,
        Rect {
            x: 0,
            y: 0,
            width: monitor.width,
            height: monitor.height,
        },
        root_size,
    )
}

/// Converts raw X11 `ZPixmap` bytes into an opaque [`RgbaImage`].
///
/// The common 32-bit little-endian BGRX desktop format uses a single-pass
/// direct write into the output buffer without zero-initialising it first.
pub fn decode_zpixmap(
    src: &[u8],
    width: u32,
    height: u32,
    layout: PixelLayout,
) -> Result<RgbaImage, String> {
    if width == 0 || height == 0 {
        return Err("cannot decode an empty image".to_owned());
    }
    let stride =
        row_stride(width, layout.bits_per_pixel, layout.scanline_pad).ok_or_else(|| {
            format!(
                "unsupported X11 pixel format: {} bpp",
                layout.bits_per_pixel
            )
        })?;
    let required = stride
        .checked_mul(height as usize)
        .ok_or_else(|| "image size overflow".to_owned())?;
    if src.len() < required {
        return Err(format!(
            "X11 SHM image truncated: got {} bytes, expected at least {required}",
            src.len()
        ));
    }
    if layout.red_mask == 0 || layout.green_mask == 0 || layout.blue_mask == 0 {
        return Err("unsupported X11 visual without RGB channel masks".to_owned());
    }

    let w = width as usize;
    let h = height as usize;

    let rgba = match (
        layout.bits_per_pixel,
        layout.byte_order,
        layout.red_mask,
        layout.green_mask,
        layout.blue_mask,
    ) {
        // Standard 24/32-bit little-endian X11 desktop (BGRX / BGRA).
        // 32 bpp rows are always 32-bit aligned, so stride == width * 4.
        (32, ByteOrder::LsbFirst, 0x00ff_0000, 0x0000_ff00, 0x0000_00ff) => {
            decode_bgrx32(src, w, h)
        }
        // 24/32-bit little-endian RGBX.
        (32, ByteOrder::LsbFirst, 0x0000_00ff, 0x0000_ff00, 0x00ff_0000) => {
            decode_rgbx32(src, w, h)
        }
        // Any other TrueColor/DirectColor layout (10-bit/30-bit, MSB-first,
        // packed 24bpp, 16bpp RGB565/555, 8bpp TrueColor).
        _ => decode_masked(src, w, h, stride, layout),
    };

    RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "could not construct RGBA image from X11 SHM pixels".to_owned())
}

/// The 32-bit little-endian BGRX layout most X11 desktops use.
fn is_bgrx32(layout: PixelLayout) -> bool {
    layout.bits_per_pixel == 32
        && layout.byte_order == ByteOrder::LsbFirst
        && (layout.red_mask, layout.green_mask, layout.blue_mask)
            == (0x00ff_0000, 0x0000_ff00, 0x0000_00ff)
}

fn decode_bgrx32(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let total = width * height * 4;
    let mut out = Vec::with_capacity(total);
    let dst = &mut out.spare_capacity_mut()[..total];
    let src_pixels = src[..total].as_chunks::<4>().0;
    let dst_pixels = dst.as_chunks_mut::<4>().0;
    for (s, d) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
        d[0].write(s[2]);
        d[1].write(s[1]);
        d[2].write(s[0]);
        d[3].write(255);
    }
    // SAFETY: every element in `0..total` was written by the loop above.
    unsafe { out.set_len(total) };
    out
}

fn decode_rgbx32(src: &[u8], width: usize, height: usize) -> Vec<u8> {
    let total = width * height * 4;
    let mut out = Vec::with_capacity(total);
    let dst = &mut out.spare_capacity_mut()[..total];
    let src_pixels = src[..total].as_chunks::<4>().0;
    let dst_pixels = dst.as_chunks_mut::<4>().0;
    for (s, d) in src_pixels.iter().zip(dst_pixels.iter_mut()) {
        d[0].write(s[0]);
        d[1].write(s[1]);
        d[2].write(s[2]);
        d[3].write(255);
    }
    // SAFETY: every element in `0..total` was written by the loop above.
    unsafe { out.set_len(total) };
    out
}

fn channel_params(mask: u32) -> (u32, u32) {
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    (shift, max)
}

#[inline]
fn scale_channel(pixel: u32, mask: u32, shift: u32, max: u32) -> u8 {
    let value = (pixel & mask) >> shift;
    if max == 255 {
        value as u8
    } else {
        ((u64::from(value) * 255 + u64::from(max) / 2) / u64::from(max)) as u8
    }
}

fn decode_masked(
    src: &[u8],
    width: usize,
    height: usize,
    stride: usize,
    layout: PixelLayout,
) -> Vec<u8> {
    let bytes_per_pixel = usize::from(layout.bits_per_pixel) / 8;
    let (r_shift, r_max) = channel_params(layout.red_mask);
    let (g_shift, g_max) = channel_params(layout.green_mask);
    let (b_shift, b_max) = channel_params(layout.blue_mask);
    let total = width * height * 4;
    let mut out = Vec::with_capacity(total);
    let dst = &mut out.spare_capacity_mut()[..total];

    for row in 0..height {
        let src_row = &src[row * stride..row * stride + width * bytes_per_pixel];
        let dst_row = &mut dst[row * width * 4..(row + 1) * width * 4];
        let dst_pixels = dst_row.as_chunks_mut::<4>().0;
        for (col, d) in dst_pixels.iter_mut().enumerate() {
            let at = col * bytes_per_pixel;
            let pixel = match (bytes_per_pixel, layout.byte_order) {
                (1, _) => u32::from(src_row[at]),
                (2, ByteOrder::LsbFirst) => {
                    u32::from(u16::from_le_bytes([src_row[at], src_row[at + 1]]))
                }
                (2, ByteOrder::MsbFirst) => {
                    u32::from(u16::from_be_bytes([src_row[at], src_row[at + 1]]))
                }
                (3, ByteOrder::LsbFirst) => {
                    u32::from(src_row[at])
                        | (u32::from(src_row[at + 1]) << 8)
                        | (u32::from(src_row[at + 2]) << 16)
                }
                (3, ByteOrder::MsbFirst) => {
                    (u32::from(src_row[at]) << 16)
                        | (u32::from(src_row[at + 1]) << 8)
                        | u32::from(src_row[at + 2])
                }
                (4, ByteOrder::LsbFirst) => u32::from_le_bytes([
                    src_row[at],
                    src_row[at + 1],
                    src_row[at + 2],
                    src_row[at + 3],
                ]),
                (4, ByteOrder::MsbFirst) => u32::from_be_bytes([
                    src_row[at],
                    src_row[at + 1],
                    src_row[at + 2],
                    src_row[at + 3],
                ]),
                _ => 0,
            };
            d[0].write(scale_channel(pixel, layout.red_mask, r_shift, r_max));
            d[1].write(scale_channel(pixel, layout.green_mask, g_shift, g_max));
            d[2].write(scale_channel(pixel, layout.blue_mask, b_shift, b_max));
            d[3].write(255);
        }
    }
    // SAFETY: every element in `0..total` was written by the loop above.
    unsafe { out.set_len(total) };
    out
}

/// How the mapped SHM buffer was allocated, so [`Drop`] unmaps it with the
/// matching syscall.
enum MappingBacking {
    Mmap,
    SysV,
}

/// A shared-memory segment attached to an X11 server and mapped into this
/// process.
struct ShmSegment {
    seg_id: shm::Seg,
    ptr: NonNull<u8>,
    len: usize,
    backing: MappingBacking,
}

// SAFETY: the mapping is process-wide and owned exclusively by `ShmSegment`;
// reads only happen through `&mut X11ShmCapturer`.
unsafe impl Send for ShmSegment {}

impl ShmSegment {
    fn as_slice(&self) -> &[u8] {
        // SAFETY: `self.ptr` points to a valid read-accessible mapping of
        // `self.len` bytes for the lifetime of `self`.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl Drop for ShmSegment {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was returned by `mmap` or `shmat` with `self.len`
        // bytes and has not been unmapped yet.
        unsafe {
            match self.backing {
                MappingBacking::Mmap => {
                    libc::munmap(self.ptr.as_ptr().cast(), self.len);
                }
                MappingBacking::SysV => {
                    libc::shmdt(self.ptr.as_ptr().cast());
                }
            }
        }
    }
}

/// Error category so the global monitor-capture pool can cache permanent
/// MIT-SHM unavailability without disabling SHM on transient errors.
#[derive(Debug)]
enum ShmError {
    /// MIT-SHM is absent or refused by the server (e.g. remote X11 forwarding).
    Unsupported(String),
    /// A recoverable error (bad geometry, RandR change, dropped connection).
    Transient(String),
}

impl ShmError {
    fn into_message(self) -> String {
        match self {
            Self::Unsupported(msg) | Self::Transient(msg) => msg,
        }
    }
}

/// An X11 connection with a reusable MIT-SHM segment for fast screen reads.
pub struct X11ShmCapturer {
    conn: RustConnection,
    screen_num: usize,
    root: u32,
    root_depth: u8,
    shm_version: (u16, u16),
    segment: Option<ShmSegment>,
}

impl X11ShmCapturer {
    /// Connects to the default X11 display and verifies MIT-SHM support.
    pub fn connect() -> Result<Self, String> {
        Self::connect_inner().map_err(ShmError::into_message)
    }

    fn connect_inner() -> Result<Self, ShmError> {
        let display = std::env::var("DISPLAY").ok();
        if !is_local_display(display.as_deref(), |path| {
            std::path::Path::new(path).exists()
        }) {
            return Err(ShmError::Unsupported(
                "MIT-SHM needs a local X11 display".to_owned(),
            ));
        }
        let (conn, screen_num) = x11rb::connect(None)
            .map_err(|err| ShmError::Transient(format!("could not connect to X11: {err}")))?;
        let has_shm = conn
            .extension_information(shm::X11_EXTENSION_NAME)
            .map_err(|err| ShmError::Transient(format!("could not query X11 extensions: {err}")))?
            .is_some();
        if !has_shm {
            return Err(ShmError::Unsupported(
                "X11 server does not advertise MIT-SHM".to_owned(),
            ));
        }
        let version = conn
            .shm_query_version()
            .map_err(|err| ShmError::Unsupported(format!("MIT-SHM version request failed: {err}")))?
            .reply()
            .map_err(|err| ShmError::Unsupported(format!("MIT-SHM query failed: {err}")))?;
        let screen = conn
            .setup()
            .roots
            .get(screen_num)
            .ok_or_else(|| ShmError::Transient("X11 screen not found".to_owned()))?;
        Ok(Self {
            root: screen.root,
            root_depth: screen.root_depth,
            conn,
            screen_num,
            shm_version: (version.major_version, version.minor_version),
            segment: None,
        })
    }

    /// Subscribes to RandR screen/output/CRTC change events on the root window
    /// so long-running recordings can detect monitor moves or resolution
    /// changes without querying RandR on every frame.
    pub fn subscribe_randr_changes(&self) {
        let mask = randr::NotifyMask::SCREEN_CHANGE
            | randr::NotifyMask::CRTC_CHANGE
            | randr::NotifyMask::OUTPUT_CHANGE;
        let _ = self.conn.randr_select_input(self.root, mask);
        let _ = self.conn.flush();
    }

    /// Drains any pending X11 events without blocking and reports whether a
    /// RandR topology or resolution change arrived since the last check.
    pub fn take_randr_change(&self) -> bool {
        let mut changed = false;
        while let Ok(Some(event)) = self.conn.poll_for_event() {
            if matches!(
                event,
                Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_)
            ) {
                changed = true;
            }
        }
        changed
    }

    /// Queries the live active RandR monitors in physical root-window pixels.
    pub fn randr_monitors(&self) -> Result<Vec<RandrMonitor>, String> {
        let reply = self
            .conn
            .randr_get_monitors(self.root, true)
            .map_err(|err| format!("RandR GetMonitors request failed: {err}"))?
            .reply()
            .map_err(|err| format!("RandR GetMonitors reply failed: {err}"))?;
        Ok(reply
            .monitors
            .into_iter()
            .map(|monitor| RandrMonitor {
                rect: Rect {
                    x: i32::from(monitor.x),
                    y: i32::from(monitor.y),
                    width: u32::from(monitor.width),
                    height: u32::from(monitor.height),
                },
                outputs: monitor.outputs,
            })
            .collect())
    }

    /// Queries the current root window size in pixels (stays accurate after a
    /// RandR resolution change, unlike the initial X11 `Setup` reply).
    pub fn root_size(&self) -> Result<(u32, u32), String> {
        let reply = self
            .conn
            .get_geometry(self.root)
            .map_err(|err| format!("X11 GetGeometry request failed: {err}"))?
            .reply()
            .map_err(|err| format!("X11 GetGeometry reply failed: {err}"))?;
        Ok((u32::from(reply.width), u32::from(reply.height)))
    }

    /// Resolves the live physical rectangle of one RandR output.
    pub fn monitor_rect(&self, output_id: u32) -> Result<Rect, String> {
        let monitors = self.randr_monitors()?;
        resolve_monitor_rect(&monitors, output_id)
            .ok_or_else(|| format!("monitor output {output_id} is no longer connected"))
    }

    /// Pre-allocates and attaches a reusable SHM segment large enough for
    /// `width` × `height` on the root window.
    ///
    /// Calling this up front verifies that shared memory attachment actually
    /// succeeds (catching remote X11 forwarding `BadAccess` before recording
    /// starts).
    pub fn prepare_for(&mut self, width: u32, height: u32) -> Result<(), String> {
        self.prepare_for_inner(width, height)
            .map_err(ShmError::into_message)
    }

    fn prepare_for_inner(&mut self, width: u32, height: u32) -> Result<(), ShmError> {
        let (bpp, pad) = self.pixmap_format(self.root_depth)?;
        let required = required_shm_bytes(width, height, bpp, pad).ok_or_else(|| {
            ShmError::Transient(format!("unsupported capture size {width}x{height}"))
        })?;
        self.ensure_segment(required).map(|_| ())
    }

    /// Captures `rect` (in root-window physical pixels) from the root window
    /// into an [`RgbaImage`], reusing the attached SHM segment when large
    /// enough.
    #[cfg(test)]
    pub fn capture_root_rect(&mut self, rect: Rect) -> Result<RgbaImage, String> {
        self.capture_root_rect_inner(rect)
            .map_err(ShmError::into_message)
    }

    /// Like [`Self::capture_root_rect`], but keeps the common BGRX layout in
    /// its native BGRA order instead of swapping channels, for MP4 recording.
    pub fn capture_root_rect_native(&mut self, rect: Rect) -> Result<NativeFrame, String> {
        let (layout, written) = self.shm_get_image(rect).map_err(ShmError::into_message)?;
        let pixels = &self.segment_bytes().map_err(ShmError::into_message)?[..written];
        if is_bgrx32(layout) {
            let total = rect.width as usize * rect.height as usize * 4;
            return NativeFrame::from_raw(
                rect.width,
                rect.height,
                ColorOrder::Bgra,
                pixels[..total].to_vec(),
            )
            .ok_or_else(|| "could not build a BGRA frame from X11 SHM pixels".to_owned());
        }
        decode_zpixmap(pixels, rect.width, rect.height, layout).map(NativeFrame::from_rgba)
    }

    fn capture_root_rect_inner(&mut self, rect: Rect) -> Result<RgbaImage, ShmError> {
        let (layout, written) = self.shm_get_image(rect)?;
        decode_zpixmap(
            &self.segment_bytes()?[..written],
            rect.width,
            rect.height,
            layout,
        )
        .map_err(ShmError::Transient)
    }

    fn segment_bytes(&self) -> Result<&[u8], ShmError> {
        self.segment
            .as_ref()
            .map(ShmSegment::as_slice)
            .ok_or_else(|| ShmError::Transient("SHM segment missing after attach".to_owned()))
    }

    /// Asks the server to write `rect` into the SHM segment, returning its
    /// pixel layout and the number of bytes written.
    fn shm_get_image(&mut self, rect: Rect) -> Result<(PixelLayout, usize), ShmError> {
        let x = i16::try_from(rect.x)
            .map_err(|_| ShmError::Transient("capture x exceeds X11 i16 range".to_owned()))?;
        let y = i16::try_from(rect.y)
            .map_err(|_| ShmError::Transient("capture y exceeds X11 i16 range".to_owned()))?;
        let width = u16::try_from(rect.width)
            .map_err(|_| ShmError::Transient("capture width exceeds X11 u16 range".to_owned()))?;
        let height = u16::try_from(rect.height)
            .map_err(|_| ShmError::Transient("capture height exceeds X11 u16 range".to_owned()))?;
        if width == 0 || height == 0 {
            return Err(ShmError::Transient(
                "cannot capture an empty area".to_owned(),
            ));
        }

        let (bpp, pad) = self.pixmap_format(self.root_depth)?;
        let required = required_shm_bytes(rect.width, rect.height, bpp, pad).ok_or_else(|| {
            ShmError::Transient(format!(
                "capture size {}x{} overflows",
                rect.width, rect.height
            ))
        })?;
        let seg_id = self.ensure_segment(required)?;

        let reply = self
            .conn
            .shm_get_image(
                self.root,
                x,
                y,
                width,
                height,
                !0u32,
                ImageFormat::Z_PIXMAP.into(),
                seg_id,
                0,
            )
            .map_err(|err| ShmError::Transient(format!("MIT-SHM GetImage request failed: {err}")))?
            .reply()
            .map_err(|err| ShmError::Transient(format!("MIT-SHM GetImage failed: {err}")))?;

        let layout = self.pixel_layout(reply.depth, reply.visual)?;
        let written = reply.size as usize;
        let len = self.segment_bytes()?.len();
        if written > len || written < required {
            return Err(ShmError::Transient(format!(
                "MIT-SHM reply size {written} does not fit segment size {len} and frame size {required}"
            )));
        }
        Ok((layout, written))
    }

    fn pixmap_format(&self, depth: u8) -> Result<(u8, u8), ShmError> {
        self.conn
            .setup()
            .pixmap_formats
            .iter()
            .find(|format| format.depth == depth)
            .map(|format| (format.bits_per_pixel, format.scanline_pad))
            .ok_or_else(|| ShmError::Unsupported(format!("no X11 pixmap format for depth {depth}")))
    }

    fn pixel_layout(&self, depth: u8, visual_id: Visualid) -> Result<PixelLayout, ShmError> {
        let (bits_per_pixel, scanline_pad) = self.pixmap_format(depth)?;
        let byte_order = match self.conn.setup().image_byte_order {
            ImageOrder::LSB_FIRST => ByteOrder::LsbFirst,
            ImageOrder::MSB_FIRST => ByteOrder::MsbFirst,
            other => {
                return Err(ShmError::Unsupported(format!(
                    "unsupported X11 image byte order: {other:?}"
                )));
            }
        };
        let screen = self
            .conn
            .setup()
            .roots
            .get(self.screen_num)
            .ok_or_else(|| ShmError::Transient("X11 screen not found".to_owned()))?;
        let find_visual = |target: Visualid| {
            screen
                .allowed_depths
                .iter()
                .flat_map(|allowed| allowed.visuals.iter())
                .find(|visual| visual.visual_id == target)
        };
        let visual = find_visual(visual_id)
            .or_else(|| find_visual(screen.root_visual))
            .ok_or_else(|| {
                ShmError::Unsupported(format!("no X11 visual info for id {visual_id}"))
            })?;
        Ok(PixelLayout {
            bits_per_pixel,
            scanline_pad,
            byte_order,
            red_mask: visual.red_mask,
            green_mask: visual.green_mask,
            blue_mask: visual.blue_mask,
        })
    }

    fn detach_current(&mut self) {
        if let Some(segment) = self.segment.take() {
            let _ = self.conn.shm_detach(segment.seg_id);
            let _ = self.conn.flush();
            drop(segment);
        }
    }

    fn ensure_segment(&mut self, required_bytes: usize) -> Result<shm::Seg, ShmError> {
        if let Some(segment) = &self.segment
            && segment.len >= required_bytes
        {
            return Ok(segment.seg_id);
        }
        // Release the smaller segment before allocating a larger one so peak
        // shared-memory usage stays bounded to one frame.
        self.detach_current();
        let segment = self.allocate_segment(required_bytes)?;
        let seg_id = segment.seg_id;
        self.segment = Some(segment);
        Ok(seg_id)
    }

    fn allocate_segment(&self, len: usize) -> Result<ShmSegment, ShmError> {
        // Prefer MIT-SHM 1.2 fd passing (`CreateSegment`): works across
        // sandboxes and UID boundaries with no SysV IPC keys to clean up.
        let mut fd_error = None;
        if self.shm_version >= (1, 2) {
            match self.allocate_fd_segment(len) {
                Ok(segment) => return Ok(segment),
                Err(err) => fd_error = Some(err),
            }
        }
        // Fall back to classic SysV shared memory (`shmget` + `shm_attach`)
        // for MIT-SHM 1.0/1.1 servers or servers without `CreateSegment`.
        self.allocate_sysv_segment(len).map_err(|sysv_err| {
            let detail = match fd_error {
                Some(fd_err) => format!("MIT-SHM fd ({fd_err}) and SysV ({sysv_err}) both failed"),
                None => format!("MIT-SHM SysV failed: {sysv_err}"),
            };
            ShmError::Unsupported(detail)
        })
    }

    fn allocate_fd_segment(&self, len: usize) -> Result<ShmSegment, String> {
        let size_u32 = u32::try_from(len).map_err(|_| "SHM size exceeds u32".to_owned())?;
        let seg_id = self
            .conn
            .generate_id()
            .map_err(|err| format!("generate_id failed: {err}"))?;
        // `read_only = false`: the X server writes captured pixels into this segment.
        let reply = self
            .conn
            .shm_create_segment(seg_id, size_u32, false)
            .map_err(|err| format!("CreateSegment request failed: {err}"))?
            .reply()
            .map_err(|err| format!("CreateSegment reply failed: {err}"))?;
        // SAFETY: `reply.shm_fd` is a valid open fd returned by the X server
        // with at least `len` bytes.
        let mapped = unsafe {
            libc::mmap(
                ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                reply.shm_fd.as_raw_fd(),
                0,
            )
        };
        if mapped == libc::MAP_FAILED {
            let err = std::io::Error::last_os_error();
            let _ = self.conn.shm_detach(seg_id);
            let _ = self.conn.flush();
            return Err(format!("mmap failed: {err}"));
        }
        let Some(ptr) = NonNull::new(mapped.cast::<u8>()) else {
            // SAFETY: `mapped` was returned by `mmap`.
            unsafe { libc::munmap(mapped, len) };
            let _ = self.conn.shm_detach(seg_id);
            let _ = self.conn.flush();
            return Err("mmap returned a null pointer".to_owned());
        };
        Ok(ShmSegment {
            seg_id,
            ptr,
            len,
            backing: MappingBacking::Mmap,
        })
    }

    fn allocate_sysv_segment(&self, len: usize) -> Result<ShmSegment, String> {
        // SAFETY: allocates a private SysV shared-memory segment of `len` bytes.
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, len, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return Err(format!(
                "shmget failed: {}",
                std::io::Error::last_os_error()
            ));
        }
        // SAFETY: attaches the segment we just created read-only in this process.
        let mapped = unsafe { libc::shmat(shmid, ptr::null(), libc::SHM_RDONLY) };
        if mapped == (-1isize) as *mut libc::c_void {
            let err = std::io::Error::last_os_error();
            // SAFETY: marks the unused segment for removal immediately.
            unsafe { libc::shmctl(shmid, libc::IPC_RMID, ptr::null_mut()) };
            return Err(format!("shmat failed: {err}"));
        }
        let Some(ptr) = NonNull::new(mapped.cast::<u8>()) else {
            // SAFETY: detaches and removes the segment we just attached.
            unsafe {
                libc::shmdt(mapped);
                libc::shmctl(shmid, libc::IPC_RMID, ptr::null_mut());
            }
            return Err("shmat returned a null pointer".to_owned());
        };
        let seg_id = match self.conn.generate_id() {
            Ok(id) => id,
            Err(err) => {
                // SAFETY: detaches and removes the segment before returning.
                unsafe {
                    libc::shmdt(mapped);
                    libc::shmctl(shmid, libc::IPC_RMID, ptr::null_mut());
                }
                return Err(format!("generate_id failed: {err}"));
            }
        };
        // `read_only = false`: the X server writes captured pixels into this segment.
        // `.check()` synchronises so the server attaches before `IPC_RMID`, and
        // immediately surfaces `BadAccess` over remote X11 forwarding.
        let attach = self
            .conn
            .shm_attach(seg_id, shmid as u32, false)
            .map_err(|err| format!("shm_attach request failed: {err}"))
            .and_then(|cookie| {
                cookie
                    .check()
                    .map_err(|err| format!("shm_attach rejected by X server: {err}"))
            });
        // Mark for automatic kernel cleanup once both client and server detach,
        // even if the process terminates unexpectedly.
        // SAFETY: `shmid` is valid; either the server already attached or we are
        // about to detach and discard it.
        unsafe { libc::shmctl(shmid, libc::IPC_RMID, ptr::null_mut()) };
        if let Err(err) = attach {
            // SAFETY: detaches our local mapping on attach failure.
            unsafe { libc::shmdt(mapped) };
            return Err(err);
        }
        Ok(ShmSegment {
            seg_id,
            ptr,
            len,
            backing: MappingBacking::SysV,
        })
    }

    /// Captures a batch of RandR outputs on one shared connection and SHM
    /// segment, pre-sizing the segment to the largest monitor in the batch.
    fn capture_outputs_inner(&mut self, output_ids: &[u32]) -> Result<Vec<RgbaImage>, ShmError> {
        if output_ids.is_empty() {
            return Ok(Vec::new());
        }
        let monitors = self.randr_monitors().map_err(ShmError::Transient)?;
        let root_size = self.root_size().map_err(ShmError::Transient)?;
        let rects: Vec<Rect> = output_ids
            .iter()
            .map(|&id| {
                let monitor = resolve_monitor_rect(&monitors, id).ok_or_else(|| {
                    ShmError::Transient(format!("monitor output {id} is no longer connected"))
                })?;
                monitor_rect_in_root(monitor, root_size).map_err(ShmError::Transient)
            })
            .collect::<Result<_, _>>()?;

        // Size the reusable segment once for the largest monitor so multi-monitor
        // freezes do not reallocate midway through the batch.
        let (bpp, pad) = self.pixmap_format(self.root_depth)?;
        let max_bytes = rects
            .iter()
            .map(|rect| required_shm_bytes(rect.width, rect.height, bpp, pad))
            .collect::<Option<Vec<_>>>()
            .and_then(|sizes| sizes.into_iter().max())
            .ok_or_else(|| ShmError::Transient("invalid monitor size".to_owned()))?;
        self.ensure_segment(max_bytes)?;

        let mut images = Vec::with_capacity(rects.len());
        for rect in rects {
            images.push(self.capture_root_rect_inner(rect)?);
        }
        Ok(images)
    }
}

impl Drop for X11ShmCapturer {
    fn drop(&mut self) {
        self.detach_current();
    }
}

/// Global reusable capturer for one-shot monitor freezes (`screen.rs`).
enum PoolState {
    Uninit,
    Ready {
        display: Option<OsString>,
        capturer: Box<X11ShmCapturer>,
    },
    Unavailable {
        display: Option<OsString>,
    },
}

static MONITOR_POOL: Mutex<PoolState> = Mutex::new(PoolState::Uninit);

/// Captures each RandR output in `output_ids` using a reusable X11 connection
/// and MIT-SHM segment.
pub fn capture_outputs(output_ids: &[u32]) -> Result<Vec<RgbaImage>, String> {
    if !should_use() {
        return Err("X11 MIT-SHM is disabled or running on Wayland".to_owned());
    }
    let current_display = std::env::var_os("DISPLAY");
    let mut pool = MONITOR_POOL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // Invalidate cached state if `DISPLAY` changed (e.g. across test runs).
    let display_matches = match &*pool {
        PoolState::Ready { display, .. } | PoolState::Unavailable { display } => {
            display == &current_display
        }
        PoolState::Uninit => true,
    };
    if !display_matches {
        *pool = PoolState::Uninit;
    }

    if matches!(&*pool, PoolState::Unavailable { .. }) {
        return Err("MIT-SHM is unavailable on this X11 display".to_owned());
    }

    // Attempt once with the cached capturer (if any), and retry once on a fresh
    // connection if the cached X11 connection broke.
    for attempt in 0..2 {
        let had_cached = matches!(&*pool, PoolState::Ready { .. });
        if !had_cached {
            match X11ShmCapturer::connect_inner() {
                Ok(capturer) => {
                    *pool = PoolState::Ready {
                        display: current_display.clone(),
                        capturer: Box::new(capturer),
                    };
                }
                Err(ShmError::Unsupported(msg)) => {
                    *pool = PoolState::Unavailable {
                        display: current_display,
                    };
                    return Err(msg);
                }
                Err(ShmError::Transient(msg)) => {
                    return Err(msg);
                }
            }
        }

        let result = match &mut *pool {
            PoolState::Ready { capturer, .. } => capturer.capture_outputs_inner(output_ids),
            _ => unreachable!(),
        };

        match result {
            Ok(images) => return Ok(images),
            Err(ShmError::Unsupported(msg)) => {
                *pool = PoolState::Unavailable {
                    display: current_display,
                };
                return Err(msg);
            }
            Err(ShmError::Transient(msg)) => {
                *pool = PoolState::Uninit;
                if !had_cached || attempt == 1 {
                    return Err(msg);
                }
            }
        }
    }

    Err("MIT-SHM capture failed".to_owned())
}

/// Captures a single RandR output using the shared MIT-SHM monitor pool.
pub fn capture_output(output_id: u32) -> Result<RgbaImage, String> {
    capture_outputs(&[output_id])?
        .into_iter()
        .next()
        .ok_or_else(|| "MIT-SHM returned no monitor image".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn bgrx_layout() -> PixelLayout {
        PixelLayout {
            bits_per_pixel: 32,
            scanline_pad: 32,
            byte_order: ByteOrder::LsbFirst,
            red_mask: 0x00ff_0000,
            green_mask: 0x0000_ff00,
            blue_mask: 0x0000_00ff,
        }
    }

    #[test]
    fn wayland_and_disable_env_checks_behave_as_expected() {
        assert!(!is_wayland_env(None, None));
        assert!(!is_wayland_env(
            Some(OsStr::new("")),
            Some(OsStr::new("x11"))
        ));
        assert!(is_wayland_env(Some(OsStr::new("wayland-0")), None));
        assert!(is_wayland_env(None, Some(OsStr::new("wayland"))));
        assert!(is_wayland_env(None, Some(OsStr::new("Wayland"))));

        assert!(!is_disabled_value(None));
        assert!(!is_disabled_value(Some(OsStr::new(""))));
        assert!(!is_disabled_value(Some(OsStr::new("0"))));
        assert!(!is_disabled_value(Some(OsStr::new("false"))));
        assert!(!is_disabled_value(Some(OsStr::new("FALSE"))));
        assert!(is_disabled_value(Some(OsStr::new("1"))));
        assert!(is_disabled_value(Some(OsStr::new("true"))));
        assert!(is_disabled_value(Some(OsStr::new("yes"))));
    }

    #[test]
    fn only_local_unix_socket_displays_use_mit_shm() {
        let x0 = |path: &str| path == "/tmp/.X11-unix/X0";
        assert!(is_local_display(Some(":0"), x0));
        assert!(is_local_display(Some(":0.0"), x0));
        assert!(is_local_display(Some("unix/:0"), x0));
        // `ssh -X` forwarding and remote displays go over TCP.
        assert!(!is_local_display(Some("localhost:10.0"), |_| true));
        assert!(!is_local_display(Some("192.168.1.5:0"), |_| true));
        assert!(!is_local_display(Some("tcp/localhost:0"), |_| true));
        // No socket: x11rb would fall back to TCP localhost.
        assert!(!is_local_display(Some(":1"), x0));
        assert!(!is_local_display(None, x0));
        assert!(!is_local_display(Some("not a display"), x0));
    }

    #[test]
    fn row_stride_and_required_bytes_respect_scanline_padding() {
        // 32 bpp needs no extra padding at 32-bit scanline pad.
        assert_eq!(row_stride(1920, 32, 32), Some(1920 * 4));
        assert_eq!(
            required_shm_bytes(1920, 1080, 32, 32),
            Some(1920 * 1080 * 4)
        );

        // 16 bpp with odd width pads to 4-byte boundary when scanline_pad=32.
        assert_eq!(row_stride(3, 16, 32), Some(8));
        assert_eq!(row_stride(3, 16, 16), Some(6));

        // 24 bpp packed: 1 pixel = 24 bits -> padded to 32 bits (4 bytes).
        assert_eq!(row_stride(1, 24, 32), Some(4));
        assert_eq!(row_stride(3, 24, 32), Some(12));

        // 8 bpp: 5 pixels -> padded to 8 bytes.
        assert_eq!(row_stride(5, 8, 32), Some(8));

        // Invalid dimensions, bpp, or pad are rejected.
        assert_eq!(row_stride(0, 32, 32), None);
        assert_eq!(row_stride(10, 12, 32), None);
        assert_eq!(row_stride(10, 32, 64), None);
        assert_eq!(required_shm_bytes(10, 0, 32, 32), None);
        // Overflowing u32::MAX is rejected.
        assert_eq!(required_shm_bytes(65_535, 65_535, 32, 32), None);
    }

    #[test]
    fn resolve_monitor_and_translate_regions_for_multi_monitor_layouts() {
        let monitors = vec![
            RandrMonitor {
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
                outputs: vec![66],
            },
            RandrMonitor {
                rect: Rect {
                    x: 1920,
                    y: 120,
                    width: 2560,
                    height: 1440,
                },
                outputs: vec![67, 68],
            },
        ];
        let secondary = resolve_monitor_rect(&monitors, 68).unwrap();
        assert_eq!(
            secondary,
            Rect {
                x: 1920,
                y: 120,
                width: 2560,
                height: 1440,
            }
        );
        assert_eq!(resolve_monitor_rect(&monitors, 99), None);

        let root_size = (4480, 1560);
        // Partial region on secondary monitor translates into root coordinates.
        let translated = capture_rect_in_root(
            secondary,
            Rect {
                x: 100,
                y: 50,
                width: 800,
                height: 600,
            },
            root_size,
        )
        .unwrap();
        assert_eq!(
            translated,
            Rect {
                x: 2020,
                y: 170,
                width: 800,
                height: 600,
            }
        );

        // Full monitor check works for both monitors.
        assert_eq!(
            monitor_rect_in_root(secondary, root_size).unwrap(),
            secondary
        );

        // Region past the monitor's right edge (e.g. after resolution shrink) fails.
        assert!(
            capture_rect_in_root(
                secondary,
                Rect {
                    x: 2000,
                    y: 0,
                    width: 600,
                    height: 100,
                },
                root_size,
            )
            .is_err()
        );

        // Region past root window bounds fails even if monitor metadata is stale.
        assert!(monitor_rect_in_root(secondary, (3000, 1560)).is_err());

        // Negative or zero-sized region fails.
        assert!(
            capture_rect_in_root(
                secondary,
                Rect {
                    x: -1,
                    y: 0,
                    width: 10,
                    height: 10,
                },
                root_size,
            )
            .is_err()
        );
        assert!(
            capture_rect_in_root(
                secondary,
                Rect {
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 10,
                },
                root_size,
            )
            .is_err()
        );
    }

    #[test]
    fn decode_bgrx32_swaps_channels_and_sets_opaque_alpha() {
        // 2x2 BGRX with arbitrary padding byte (0x00 and 0x42).
        let src = [
            // Row 0: (R=10, G=20, B=30), (R=40, G=50, B=60)
            30, 20, 10, 0, 60, 50, 40, 0x42,
            // Row 1: (R=70, G=80, B=90), (R=100, G=110, B=120)
            90, 80, 70, 0, 120, 110, 100, 255,
        ];
        let image = decode_zpixmap(&src, 2, 2, bgrx_layout()).unwrap();
        assert_eq!(image.dimensions(), (2, 2));
        assert_eq!(image.get_pixel(0, 0), &Rgba([10, 20, 30, 255]));
        assert_eq!(image.get_pixel(1, 0), &Rgba([40, 50, 60, 255]));
        assert_eq!(image.get_pixel(0, 1), &Rgba([70, 80, 90, 255]));
        assert_eq!(image.get_pixel(1, 1), &Rgba([100, 110, 120, 255]));
    }

    #[test]
    fn decode_rgbx32_preserves_order_and_sets_opaque_alpha() {
        let layout = PixelLayout {
            bits_per_pixel: 32,
            scanline_pad: 32,
            byte_order: ByteOrder::LsbFirst,
            red_mask: 0x0000_00ff,
            green_mask: 0x0000_ff00,
            blue_mask: 0x00ff_0000,
        };
        let src = [10, 20, 30, 0, 40, 50, 60, 12];
        let image = decode_zpixmap(&src, 2, 1, layout).unwrap();
        assert_eq!(image.get_pixel(0, 0), &Rgba([10, 20, 30, 255]));
        assert_eq!(image.get_pixel(1, 0), &Rgba([40, 50, 60, 255]));
    }

    #[test]
    fn decode_16bpp_rgb565_with_scanline_padding() {
        let layout = PixelLayout {
            bits_per_pixel: 16,
            scanline_pad: 32,
            byte_order: ByteOrder::LsbFirst,
            red_mask: 0xf800,
            green_mask: 0x07e0,
            blue_mask: 0x001f,
        };
        // 1x2 image -> 2 bytes per row padded to 4 bytes per row.
        // Pixel (0,0): pure red (0xf800); Pixel (0,1): pure green (0x07e0).
        let mut src = Vec::new();
        src.extend_from_slice(&0xf800u16.to_le_bytes());
        src.extend_from_slice(&[0xaa, 0xbb]); // scanline padding
        src.extend_from_slice(&0x07e0u16.to_le_bytes());
        src.extend_from_slice(&[0xcc, 0xdd]); // scanline padding

        let image = decode_zpixmap(&src, 1, 2, layout).unwrap();
        assert_eq!(image.get_pixel(0, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(image.get_pixel(0, 1), &Rgba([0, 255, 0, 255]));
    }

    #[test]
    fn decode_30bit_and_msb_first_and_24bpp_packed() {
        // 10-bit per channel (30-bit depth in 32 bpp) little-endian.
        let layout_10bit = PixelLayout {
            bits_per_pixel: 32,
            scanline_pad: 32,
            byte_order: ByteOrder::LsbFirst,
            red_mask: 0x3ff0_0000,
            green_mask: 0x000f_fc00,
            blue_mask: 0x0000_03ff,
        };
        let pixel: u32 = (1023 << 20) | (512 << 10);
        let image = decode_zpixmap(&pixel.to_le_bytes(), 1, 1, layout_10bit).unwrap();
        assert_eq!(image.get_pixel(0, 0), &Rgba([255, 128, 0, 255]));

        // MSB-first 32 bpp XRGB.
        let layout_msb = PixelLayout {
            bits_per_pixel: 32,
            scanline_pad: 32,
            byte_order: ByteOrder::MsbFirst,
            red_mask: 0x00ff_0000,
            green_mask: 0x0000_ff00,
            blue_mask: 0x0000_00ff,
        };
        let src_msb = [0, 12, 34, 56];
        let image = decode_zpixmap(&src_msb, 1, 1, layout_msb).unwrap();
        assert_eq!(image.get_pixel(0, 0), &Rgba([12, 34, 56, 255]));

        // Packed 24 bpp LSB-first with 1-byte scanline padding for 1 pixel.
        let layout_24 = PixelLayout {
            bits_per_pixel: 24,
            scanline_pad: 32,
            byte_order: ByteOrder::LsbFirst,
            red_mask: 0x00ff_0000,
            green_mask: 0x0000_ff00,
            blue_mask: 0x0000_00ff,
        };
        let src_24 = [56, 34, 12, 0xff];
        let image = decode_zpixmap(&src_24, 1, 1, layout_24).unwrap();
        assert_eq!(image.get_pixel(0, 0), &Rgba([12, 34, 56, 255]));
    }

    #[test]
    fn decode_rejects_invalid_buffers_and_visuals() {
        let layout = bgrx_layout();
        assert!(decode_zpixmap(&[0; 16], 0, 2, layout).is_err());
        assert!(decode_zpixmap(&[0; 12], 2, 2, layout).is_err());

        let no_masks = PixelLayout {
            red_mask: 0,
            ..layout
        };
        assert!(decode_zpixmap(&[0; 16], 2, 2, no_masks).is_err());
    }

    #[test]
    #[ignore = "requires a live X11 display (run under xvfb-run)"]
    fn live_x11_shm_matches_xcap_with_painted_pixels_regions_sysv_and_reuse() {
        use x11rb::protocol::xproto::{CreateGCAux, Rectangle};

        let mut capturer = X11ShmCapturer::connect().expect("connect to X11 with MIT-SHM");
        let root_size = capturer.root_size().expect("query root size");
        assert!(root_size.0 >= 1280 && root_size.1 >= 720);

        // Paint distinct solid rectangles onto the root window so we verify
        // real non-zero R/G/B channel order and exact (x, y) offsets rather
        // than an all-black framebuffer.
        let gc = capturer.conn.generate_id().expect("gc id");
        capturer
            .conn
            .create_gc(gc, capturer.root, &CreateGCAux::new())
            .expect("create gc");
        let paint =
            |conn: &RustConnection, root: u32, color: u32, x: i16, y: i16, w: u16, h: u16| {
                conn.change_gc(
                    gc,
                    &x11rb::protocol::xproto::ChangeGCAux::new().foreground(color),
                )
                .expect("change gc");
                conn.poly_fill_rectangle(
                    root,
                    gc,
                    &[Rectangle {
                        x,
                        y,
                        width: w,
                        height: h,
                    }],
                )
                .expect("fill rect");
            };
        // 24-bit TrueColor pixels are 0x00RRGGBB.
        paint(&capturer.conn, capturer.root, 0x00e0_2030, 20, 30, 100, 80);
        paint(
            &capturer.conn,
            capturer.root,
            0x0010_c840,
            700,
            200,
            200,
            150,
        );
        paint(
            &capturer.conn,
            capturer.root,
            0x0028_50f0,
            1000,
            500,
            180,
            120,
        );
        capturer.conn.flush().expect("flush paints");
        let _ = capturer
            .conn
            .get_geometry(capturer.root)
            .expect("sync")
            .reply();

        // Partial region with odd width/height overlapping the first painted rect.
        let small = Rect {
            x: 17,
            y: 23,
            width: 123,
            height: 89,
        };
        let small_img = capturer.capture_root_rect(small).expect("capture small");
        assert_eq!(small_img.dimensions(), (small.width, small.height));
        // Inside the first rect: (20, 30) in root == (3, 7) in `small`.
        assert_eq!(small_img.get_pixel(3, 7), &Rgba([0xe0, 0x20, 0x30, 255]));
        // Outside the first rect: (17, 23) in root == (0, 0) in `small`.
        assert_eq!(small_img.get_pixel(0, 0), &Rgba([0, 0, 0, 255]));
        // Recording's native BGRA frames hold the same pixels.
        let native = capturer
            .capture_root_rect_native(small)
            .expect("capture native");
        assert_eq!(native.into_rgba().as_raw(), small_img.as_raw());
        let first_len = capturer.segment.as_ref().expect("segment").len;

        // Multi-monitor / larger region capture grows the reusable segment.
        let second_half = Rect {
            x: 640,
            y: 0,
            width: root_size.0 - 640,
            height: root_size.1,
        };
        let half_img = capturer
            .capture_root_rect(second_half)
            .expect("capture offset monitor");
        assert_eq!(
            half_img.get_pixel(700 - 640, 200),
            &Rgba([0x10, 0xc8, 0x40, 255])
        );
        assert_eq!(
            half_img.get_pixel(1000 - 640, 500),
            &Rgba([0x28, 0x50, 0xf0, 255])
        );
        let half_len = capturer.segment.as_ref().expect("segment").len;
        assert!(half_len > first_len);

        // Full-screen capture grows the segment again.
        let full = Rect {
            x: 0,
            y: 0,
            width: root_size.0,
            height: root_size.1,
        };
        let full_img = capturer.capture_root_rect(full).expect("capture full");
        assert_eq!(full_img.dimensions(), root_size);
        let grown_len = capturer.segment.as_ref().expect("segment").len;
        assert!(grown_len > half_len);

        // Smaller capture after resolution shrink reuses the segment without reallocating.
        let grown_seg_id = capturer.segment.as_ref().expect("segment").seg_id;
        let small_again = capturer
            .capture_root_rect(small)
            .expect("capture small again");
        assert_eq!(
            capturer.segment.as_ref().expect("segment").seg_id,
            grown_seg_id
        );
        assert_eq!(small_again.as_raw(), small_img.as_raw());

        // Out-of-bounds rectangle (as after a resolution shrink) fails cleanly.
        let out_of_bounds = Rect {
            x: root_size.0 as i32 - 10,
            y: 0,
            width: 50,
            height: 50,
        };
        assert!(capturer.capture_root_rect(out_of_bounds).is_err());

        // Compare pixel-for-pixel with xcap monitor and partial-region capture.
        let xcap_monitors = xcap::Monitor::all().expect("list xcap monitors");
        let xcap_full = xcap_monitors[0].capture_image().expect("xcap full");
        assert_eq!(full_img.dimensions(), xcap_full.dimensions());
        assert_eq!(full_img.as_raw(), xcap_full.as_raw());

        let xcap_region = xcap_monitors[0]
            .capture_region(small.x as u32, small.y as u32, small.width, small.height)
            .expect("xcap partial region");
        assert_eq!(small_img.as_raw(), xcap_region.as_raw());

        // Explicitly exercise the SysV SHM allocation path too.
        capturer.detach_current();
        capturer.shm_version = (1, 1);
        let sysv_img = capturer.capture_root_rect(small).expect("SysV SHM capture");
        assert_eq!(sysv_img.as_raw(), xcap_region.as_raw());

        // End-to-end screen.rs + frames.rs APIs on X11.
        let monitors = crate::screen::monitors().expect("screen::monitors");
        let frozen = crate::screen::capture_monitors().expect("screen::capture_monitors");
        assert_eq!(frozen.len(), monitors.len());
        assert_eq!(frozen[0].1.as_raw(), xcap_full.as_raw());

        let single = crate::screen::capture_monitor(0).expect("screen::capture_monitor");
        assert_eq!(single.as_raw(), xcap_full.as_raw());

        let mut source = crate::frames::open(&monitors[0], small, 60, false).expect("frames::open");
        let grabbed = source.grab().expect("frames grab");
        assert_eq!(grabbed.image.as_raw(), xcap_region.as_raw());

        let mut sync_source =
            crate::frames::open_synchronous(&monitors[0], small).expect("frames::open_synchronous");
        let sync_grabbed = sync_source.grab().expect("sync grab");
        assert_eq!(sync_grabbed.image.as_raw(), xcap_region.as_raw());

        let _ = capturer.conn.free_gc(gc);
    }

    #[test]
    #[ignore = "requires a live X11 display without MIT-SHM (run under Xvfb -extension MIT-SHM)"]
    fn live_x11_falls_back_to_xcap_when_mit_shm_is_unavailable() {
        assert!(
            X11ShmCapturer::connect().is_err(),
            "expected MIT-SHM to be absent on this Xvfb"
        );
        let frozen = crate::screen::capture_monitors().expect("fallback screen::capture_monitors");
        assert!(!frozen.is_empty());
        let region = Rect {
            x: 10,
            y: 10,
            width: 100,
            height: 80,
        };
        let mut source =
            crate::frames::open(&frozen[0].0, region, 60, false).expect("fallback frames::open");
        let grabbed = source.grab().expect("fallback grab");
        assert_eq!(grabbed.image.dimensions(), (100, 80));
    }

    #[test]
    #[ignore = "requires a live 16-bit X11 display (run under Xvfb -screen 0 800x600x16)"]
    fn live_x11_16bpp_odd_width_capture_matches_xcap() {
        let mut capturer = X11ShmCapturer::connect().expect("connect to 16bpp X11");
        let region = Rect {
            x: 5,
            y: 7,
            width: 123,
            height: 77,
        };
        let shm_img = capturer.capture_root_rect(region).expect("16bpp SHM grab");
        let xcap_monitors = xcap::Monitor::all().expect("list xcap monitors");
        let xcap_img = xcap_monitors[0]
            .capture_region(
                region.x as u32,
                region.y as u32,
                region.width,
                region.height,
            )
            .expect("16bpp xcap grab");
        assert_eq!(shm_img.dimensions(), xcap_img.dimensions());
        assert_eq!(shm_img.as_raw(), xcap_img.as_raw());
    }
}
