//! macOS ScreenCaptureKit screen capture (`SCScreenshotManager`, macOS 14+) and
//! video streaming (`SCStream`, macOS 12.3+), plus the cross-platform pixel
//! decoding and geometry helpers they rely on.
//!
//! ScreenCaptureKit is weakly linked (`build.rs`), so Grab-it still launches on
//! macOS versions older than 12.3; callers check [`screenshot_available`] or
//! [`stream_available`] and fall back to Core Graphics (`xcap`) or
//! `AVCaptureScreenInput` when unavailable or if a capture fails.

use image::RgbaImage;

use crate::{capture::Rect, screen::MonitorInfo};

/// ScreenCaptureKit display-region geometry: a `sourceRect` in display-local
/// logical points (top-left origin) and the target output size in physical
/// pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionConfig {
    pub source_x: f64,
    pub source_y: f64,
    pub source_width: f64,
    pub source_height: f64,
    pub pixel_width: u32,
    pub pixel_height: u32,
    /// The clipped region in the monitor's image pixels.
    pub clipped: Rect,
}

/// How an `SCStream` video sample buffer's `SCFrameStatus` should be handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDecision {
    /// New complete frame pixels are ready (`SCFrameStatusComplete`).
    Accept,
    /// No new frame content (`Idle`, `Blank`, `Suspended`, `Started`, or absent).
    Ignore,
    /// The stream reported `SCFrameStatusStopped`.
    Stopped,
}

/// Interprets an `SCFrameStatus` raw `NSInteger` value from a sample buffer's
/// attachments dictionary.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn frame_decision(raw_status: Option<isize>) -> FrameDecision {
    match raw_status {
        // SCFrameStatusComplete = 0
        Some(0) => FrameDecision::Accept,
        // SCFrameStatusStopped = 5
        Some(5) => FrameDecision::Stopped,
        // Idle (1), Blank (2), Suspended (3), Started (4), unknown, or missing.
        _ => FrameDecision::Ignore,
    }
}

/// Converts a finite, positive scale factor to itself, or `1.0` otherwise.
pub fn usable_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// Computes the physical pixel dimensions for a display or window whose logical
/// size is `points_width` × `points_height` points, preferring
/// `point_pixel_scale` over `fallback_scale` when valid.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn display_pixel_size(
    points_width: f64,
    points_height: f64,
    point_pixel_scale: f64,
    fallback_scale: f64,
) -> Option<(u32, u32)> {
    if !(points_width.is_finite()
        && points_height.is_finite()
        && points_width > 0.0
        && points_height > 0.0)
    {
        return None;
    }
    let scale = if point_pixel_scale.is_finite() && point_pixel_scale > 0.0 {
        point_pixel_scale
    } else {
        usable_scale(fallback_scale)
    };
    let width = (points_width * scale).round();
    let height = (points_height * scale).round();
    if !(width.is_finite() && height.is_finite() && width >= 1.0 && height >= 1.0) {
        return None;
    }
    Some((width as u32, height as u32))
}

/// Converts a capture rectangle in monitor image pixels into a
/// ScreenCaptureKit display-local `sourceRect` (top-left origin, logical
/// points) and physical pixel output dimensions.
///
/// Unlike `AVCaptureScreenInput.cropRect` (bottom-left origin),
/// `SCStreamConfiguration.sourceRect` uses a top-left origin in the target
/// display's logical coordinate space.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn region_config(monitor: &MonitorInfo, rect: Rect) -> Option<RegionConfig> {
    let scale = usable_scale(monitor.scale_factor);
    let display_px = display_pixel_size(
        f64::from(monitor.width),
        f64::from(monitor.height),
        scale,
        1.0,
    )?;
    let clipped = crate::capture::clip_rect(rect, display_px)?;
    Some(RegionConfig {
        source_x: f64::from(clipped.x) / scale,
        source_y: f64::from(clipped.y) / scale,
        source_width: f64::from(clipped.width) / scale,
        source_height: f64::from(clipped.height) / scale,
        pixel_width: clipped.width.max(1),
        pixel_height: clipped.height.max(1),
        clipped,
    })
}

/// Maps a pointer position in `rect`'s pixel space into a delivered frame whose
/// actual pixel dimensions may differ slightly from `rect` (for example after
/// fractional-DPI rounding).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn scale_pointer_to_frame(
    pointer: (i32, i32),
    requested_size: (u32, u32),
    actual_size: (u32, u32),
) -> (i32, i32) {
    let ratio_x = f64::from(actual_size.0) / f64::from(requested_size.0.max(1));
    let ratio_y = f64::from(actual_size.1) / f64::from(requested_size.1.max(1));
    (
        (f64::from(pointer.0) * ratio_x).round() as i32,
        (f64::from(pointer.1) * ratio_y).round() as i32,
    )
}

/// Decodes a BGRA pixel buffer (such as an IOSurface-backed `CVPixelBuffer`)
/// with row stride `pitch` directly into a tightly packed RGBA [`RgbaImage`] in
/// a single pass, avoiding intermediate full-buffer copies and separate
/// channel-swap passes.
///
/// Preserves the alpha channel (display captures carry 255; window captures
/// keep transparent rounded corners). Returns `None` if dimensions are zero,
/// `pitch` is smaller than `width * 4`, or `raw` is too short.
#[cfg_attr(not(any(target_os = "macos", feature = "bench")), allow(dead_code))]
pub fn bgra_rows_to_rgba(raw: &[u8], width: u32, height: u32, pitch: usize) -> Option<RgbaImage> {
    let (w, h) = (width as usize, height as usize);
    let row_bytes = w.checked_mul(4)?;
    if w == 0 || h == 0 || pitch < row_bytes {
        return None;
    }
    let needed = (h - 1).checked_mul(pitch)?.checked_add(row_bytes)?;
    if raw.len() < needed {
        return None;
    }
    let total_bytes = row_bytes.checked_mul(h)?;
    let mut rgba = vec![0u8; total_bytes];
    for (src_row, dst_row) in raw
        .chunks(pitch)
        .take(h)
        .zip(rgba.chunks_exact_mut(row_bytes))
    {
        let (src_px, _) = src_row[..row_bytes].as_chunks::<4>();
        let (dst_px, _) = dst_row.as_chunks_mut::<4>();
        for (dst, &[b, g, r, a]) in dst_px.iter_mut().zip(src_px) {
            *dst = [r, g, b, a];
        }
    }
    RgbaImage::from_raw(width, height, rgba)
}

#[cfg(target_os = "macos")]
pub use mac::{
    VideoStream, capture_display, capture_display_region, capture_displays, capture_window,
    screenshot_available, stream_available,
};

#[cfg(target_os = "macos")]
mod mac {
    use std::{
        ffi::c_void,
        slice,
        sync::{Arc, Condvar, Mutex, mpsc},
        time::{Duration, Instant},
    };

    use block2::RcBlock;
    use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
    use image::RgbaImage;
    use objc2::{
        AllocAnyThread, DefinedClass, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
    };
    use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType, CGPoint, CGRect, CGSize};
    use objc2_core_media::{CMSampleBuffer, CMTime};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
        CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        kCVPixelFormatType_32BGRA, kCVReturnSuccess,
    };
    use objc2_foundation::{
        NSArray, NSError, NSObject, NSObjectProtocol, NSOperatingSystemVersion, NSProcessInfo,
        NSString,
    };
    use objc2_screen_capture_kit::{
        SCCaptureResolutionType, SCContentFilter, SCDisplay, SCScreenshotManager,
        SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate,
        SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType, SCWindow,
    };

    use super::{
        FrameDecision, RegionConfig, bgra_rows_to_rgba, display_pixel_size, frame_decision,
    };
    use crate::pixel_format::{ColorOrder, NativeFrame};

    /// How long `SCShareableContent` enumeration may take.
    const CONTENT_TIMEOUT: Duration = Duration::from_secs(5);
    /// How long a single `SCScreenshotManager` capture may take.
    const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
    /// How long `SCStream` gets to start and deliver its first frame.
    const START_TIMEOUT: Duration = Duration::from_secs(5);
    const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
    /// How long stopping an `SCStream` may take on drop.
    const STOP_TIMEOUT: Duration = Duration::from_secs(2);

    /// Whether ScreenCaptureKit's `SCStream` is available (macOS 12.3+).
    pub fn stream_available() -> bool {
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 12,
            minorVersion: 3,
            patchVersion: 0,
        })
    }

    /// Whether ScreenCaptureKit's `SCScreenshotManager` is available (macOS 14.0+).
    pub fn screenshot_available() -> bool {
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 14,
            minorVersion: 0,
            patchVersion: 0,
        })
    }

    /// An Objective-C object handed from a completion handler's queue to the
    /// thread waiting on it.
    struct Handed<T>(T);

    // SAFETY: only the retain count is transferred across threads; the waiting
    // thread takes exclusive ownership once received.
    unsafe impl<T> Send for Handed<T> {}

    /// Extracts an `NSError`'s description if non-null.
    fn error_text(error: *mut NSError) -> Option<String> {
        // SAFETY: ScreenCaptureKit passes a valid `NSError` pointer or null.
        unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string())
    }

    /// Reads an IOSurface-backed BGRA `CMSampleBuffer` directly into an
    /// [`RgbaImage`] in one pass, avoiding intermediate copies.
    unsafe fn sample_buffer_to_image(sample_buffer: &CMSampleBuffer) -> Option<RgbaImage> {
        unsafe { with_locked_bgra(sample_buffer, bgra_rows_to_rgba) }
    }

    /// Copies a BGRA `CMSampleBuffer` into a tightly packed BGRA
    /// [`NativeFrame`], with no channel swap, for recording.
    unsafe fn sample_buffer_to_bgra(sample_buffer: &CMSampleBuffer) -> Option<NativeFrame> {
        unsafe {
            with_locked_bgra(sample_buffer, |data, width, height, pitch| {
                let row_bytes = width as usize * 4;
                let mut packed = Vec::with_capacity(row_bytes * height as usize);
                for row in data.chunks(pitch).take(height as usize) {
                    packed.extend_from_slice(row.get(..row_bytes)?);
                }
                NativeFrame::from_raw(width, height, ColorOrder::Bgra, packed)
            })
        }
    }

    /// Locks the sample's `32BGRA` pixel buffer read-only and hands `read`
    /// its rows, width, height and row pitch.
    unsafe fn with_locked_bgra<T>(
        sample_buffer: &CMSampleBuffer,
        read: impl FnOnce(&[u8], u32, u32, usize) -> Option<T>,
    ) -> Option<T> {
        let pixels = unsafe { sample_buffer.image_buffer() }?;
        let status =
            unsafe { CVPixelBufferLockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        if status != kCVReturnSuccess {
            return None;
        }
        let result = locked_rows(&pixels, read);
        unsafe { CVPixelBufferUnlockBaseAddress(&pixels, CVPixelBufferLockFlags::ReadOnly) };
        result
    }

    /// Hands a read-only locked `32BGRA` `CVPixelBuffer`'s rows to `read`.
    fn locked_rows<T>(
        pixels: &CVPixelBuffer,
        read: impl FnOnce(&[u8], u32, u32, usize) -> Option<T>,
    ) -> Option<T> {
        if CVPixelBufferGetPixelFormatType(pixels) != kCVPixelFormatType_32BGRA {
            return None;
        }
        let width = u32::try_from(CVPixelBufferGetWidth(pixels)).ok()?;
        let height = u32::try_from(CVPixelBufferGetHeight(pixels)).ok()?;
        let pitch = CVPixelBufferGetBytesPerRow(pixels);
        let base = CVPixelBufferGetBaseAddress(pixels);
        if base.is_null() || width == 0 || height == 0 || pitch < width as usize * 4 {
            return None;
        }
        let byte_len = pitch.checked_mul(height as usize)?;
        // SAFETY: `pixels` is locked read-only by the caller, and CoreVideo
        // guarantees `bytes_per_row * height` readable bytes at `base`.
        let data = unsafe { slice::from_raw_parts(base.cast::<u8>(), byte_len) };
        read(data, width, height, pitch)
    }

    /// Reads the raw `SCFrameStatus` integer from a video `CMSampleBuffer`'s
    /// sample attachments dictionary.
    unsafe fn raw_frame_status(sample_buffer: &CMSampleBuffer) -> Option<isize> {
        let attachments = unsafe { sample_buffer.sample_attachments_array(false) }?;
        if attachments.count() == 0 {
            return None;
        }
        // SAFETY: index 0 is within `attachments`, whose items are CFDictionaries.
        let dict = unsafe { attachments.value_at_index(0) } as *const CFDictionary;
        if dict.is_null() {
            return None;
        }
        // SAFETY: `SCStreamFrameInfoStatus` is a toll-free bridged NSString key
        // available on macOS 12.3+, and `dict` is owned by `attachments`.
        let key: *const c_void = (unsafe { SCStreamFrameInfoStatus } as *const NSString).cast();
        let value = unsafe { (*dict).value(key) } as *const CFNumber;
        if value.is_null() {
            return None;
        }
        let mut raw: isize = 0;
        // SAFETY: `SCStreamFrameInfoStatus` stores an NSInteger value.
        let ok =
            unsafe { (*value).value(CFNumberType::NSIntegerType, (&mut raw as *mut isize).cast()) };
        ok.then_some(raw)
    }

    /// Queries `SCShareableContent` synchronously with a timeout.
    fn shareable_content(
        exclude_desktop_windows: bool,
        on_screen_only: bool,
    ) -> Result<Retained<SCShareableContent>, String> {
        let (tx, rx) = mpsc::channel::<Result<Handed<Retained<SCShareableContent>>, String>>();
        let handler = RcBlock::new(
            move |content: *mut SCShareableContent, error: *mut NSError| {
                // SAFETY: ScreenCaptureKit passes a valid pointer or null.
                let content = unsafe { Retained::retain(content) };
                let _ = tx.send(match content {
                    Some(content) => Ok(Handed(content)),
                    None => Err(error_text(error)
                        .unwrap_or_else(|| "could not list shareable content".to_owned())),
                });
            },
        );
        // SAFETY: the completion block only sends its result over a channel.
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                exclude_desktop_windows,
                on_screen_only,
                &handler,
            );
        }
        match rx.recv_timeout(CONTENT_TIMEOUT) {
            Ok(Ok(Handed(content))) => Ok(content),
            Ok(Err(err)) => Err(err),
            Err(_) => Err("ScreenCaptureKit did not respond in time".to_owned()),
        }
    }

    /// Finds the `SCDisplay` matching `display_id` in `content`.
    fn find_display(content: &SCShareableContent, display_id: u32) -> Option<Retained<SCDisplay>> {
        // SAFETY: reading the `displays` property on a live `SCShareableContent`.
        let displays = unsafe { content.displays() };
        for i in 0..displays.count() {
            let display = displays.objectAtIndex(i);
            // SAFETY: reading `displayID` on a live `SCDisplay`.
            if unsafe { display.displayID() } == display_id {
                return Some(display);
            }
        }
        None
    }

    /// Finds the `SCWindow` matching `window_id` in `content`.
    fn find_window(content: &SCShareableContent, window_id: u32) -> Option<Retained<SCWindow>> {
        // SAFETY: reading the `windows` property on a live `SCShareableContent`.
        let windows = unsafe { content.windows() };
        for i in 0..windows.count() {
            let window = windows.objectAtIndex(i);
            // SAFETY: reading `windowID` on a live `SCWindow`.
            if unsafe { window.windowID() } == window_id {
                return Some(window);
            }
        }
        None
    }

    /// Starts an asynchronous `SCScreenshotManager` capture for `(filter, config)`
    /// and returns the channel that receives the decoded [`RgbaImage`].
    unsafe fn start_screenshot(
        filter: &SCContentFilter,
        config: &SCStreamConfiguration,
    ) -> mpsc::Receiver<Result<RgbaImage, String>> {
        let (tx, rx) = mpsc::channel::<Result<RgbaImage, String>>();
        let handler = RcBlock::new(
            move |sample_buffer: *mut CMSampleBuffer, error: *mut NSError| {
                // SAFETY: ScreenCaptureKit passes a valid `CMSampleBuffer` or null.
                let result = match unsafe { sample_buffer.as_ref() } {
                    Some(sample_buffer) => unsafe { sample_buffer_to_image(sample_buffer) }
                        .ok_or_else(|| "ScreenCaptureKit returned an unreadable frame".to_owned()),
                    None => Err(error_text(error)
                        .unwrap_or_else(|| "ScreenCaptureKit returned no frame".to_owned())),
                };
                let _ = tx.send(result);
            },
        );
        unsafe {
            SCScreenshotManager::captureSampleBufferWithFilter_configuration_completionHandler(
                filter,
                config,
                Some(&*handler),
            );
        }
        rx
    }

    /// Waits for a screenshot receiver until `deadline`.
    fn wait_screenshot(
        rx: mpsc::Receiver<Result<RgbaImage, String>>,
        deadline: Instant,
    ) -> Result<RgbaImage, String> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(remaining) {
            Ok(result) => result,
            Err(_) => Err("ScreenCaptureKit screenshot timed out".to_owned()),
        }
    }

    /// Builds a screenshot configuration for capturing a whole `SCDisplay` at
    /// its native backing pixel resolution, with the cursor hidden.
    unsafe fn display_screenshot_config(
        filter: &SCContentFilter,
        display: &SCDisplay,
        fallback_scale: f64,
    ) -> Result<Retained<SCStreamConfiguration>, String> {
        let content_rect = unsafe { filter.contentRect() };
        let point_pixel_scale = f64::from(unsafe { filter.pointPixelScale() });
        let (points_w, points_h) =
            if content_rect.size.width > 0.0 && content_rect.size.height > 0.0 {
                (content_rect.size.width, content_rect.size.height)
            } else {
                (
                    unsafe { display.width() } as f64,
                    unsafe { display.height() } as f64,
                )
            };
        let (pixel_w, pixel_h) =
            display_pixel_size(points_w, points_h, point_pixel_scale, fallback_scale)
                .ok_or_else(|| "display reported an empty size".to_owned())?;

        let config = unsafe { SCStreamConfiguration::new() };
        unsafe {
            config.setWidth(pixel_w as usize);
            config.setHeight(pixel_h as usize);
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setShowsCursor(false);
            config.setScalesToFit(false);
            config.setCaptureResolution(SCCaptureResolutionType::Best);
        }
        Ok(config)
    }

    /// Captures all requested `(display_id, fallback_scale)` displays
    /// concurrently via `SCScreenshotManager` (macOS 14+), sharing a single
    /// `SCShareableContent` query.
    pub fn capture_displays(
        displays: &[(u32, f64)],
    ) -> Result<Vec<Result<RgbaImage, String>>, String> {
        if !screenshot_available() {
            return Err("SCScreenshotManager requires macOS 14 or later".to_owned());
        }
        let content = shareable_content(true, true)?;
        let empty_windows = NSArray::<SCWindow>::new();
        let mut pending = Vec::with_capacity(displays.len());

        for &(display_id, fallback_scale) in displays {
            let Some(sc_display) = find_display(&content, display_id) else {
                pending.push(Err(format!(
                    "display {display_id} was not in shareable content"
                )));
                continue;
            };
            // SAFETY: `sc_display` and `empty_windows` are live ObjC objects,
            // and we already verified macOS 14.0+ above.
            let started = unsafe {
                let filter = SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &sc_display,
                    &empty_windows,
                );
                display_screenshot_config(&filter, &sc_display, fallback_scale)
                    .map(|config| start_screenshot(&filter, &config))
            };
            pending.push(started);
        }

        let deadline = Instant::now() + CAPTURE_TIMEOUT;
        Ok(pending
            .into_iter()
            .map(|entry| match entry {
                Ok(rx) => wait_screenshot(rx, deadline),
                Err(err) => Err(err),
            })
            .collect())
    }

    /// Captures one display via `SCScreenshotManager` (macOS 14+).
    pub fn capture_display(display_id: u32, fallback_scale: f64) -> Result<RgbaImage, String> {
        let mut results = capture_displays(&[(display_id, fallback_scale)])?;
        results
            .pop()
            .unwrap_or_else(|| Err("no display captured".to_owned()))
    }

    /// Captures only `region` of `display_id` via `SCScreenshotManager`
    /// (macOS 14+), with the cursor hidden.
    pub fn capture_display_region(
        display_id: u32,
        region: RegionConfig,
    ) -> Result<RgbaImage, String> {
        if !screenshot_available() {
            return Err("SCScreenshotManager requires macOS 14 or later".to_owned());
        }
        let content = shareable_content(true, true)?;
        let sc_display = find_display(&content, display_id)
            .ok_or_else(|| format!("display {display_id} was not in shareable content"))?;
        let empty_windows = NSArray::<SCWindow>::new();
        let source_rect = CGRect {
            origin: CGPoint {
                x: region.source_x,
                y: region.source_y,
            },
            size: CGSize {
                width: region.source_width,
                height: region.source_height,
            },
        };
        // SAFETY: macOS 14.0+ verified above; objects live for the duration of
        // `start_screenshot`.
        let rx = unsafe {
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &sc_display,
                &empty_windows,
            );
            let config = SCStreamConfiguration::new();
            config.setSourceRect(source_rect);
            config.setWidth(region.pixel_width as usize);
            config.setHeight(region.pixel_height as usize);
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setShowsCursor(false);
            config.setScalesToFit(false);
            config.setCaptureResolution(SCCaptureResolutionType::Best);
            start_screenshot(&filter, &config)
        };
        wait_screenshot(rx, Instant::now() + CAPTURE_TIMEOUT)
    }

    /// Captures one window by `CGWindowID` via `SCScreenshotManager` (macOS 14+),
    /// omitting its drop shadow and cursor to match `CGWindowListCreateImage`.
    pub fn capture_window(window_id: u32) -> Result<RgbaImage, String> {
        if !screenshot_available() {
            return Err("SCScreenshotManager requires macOS 14 or later".to_owned());
        }
        let content = shareable_content(false, true)?;
        let sc_window = find_window(&content, window_id)
            .ok_or_else(|| format!("window {window_id} was not in shareable content"))?;
        // SAFETY: macOS 14.0+ verified above; `sc_window` is a live `SCWindow`.
        let rx = unsafe {
            let filter = SCContentFilter::initWithDesktopIndependentWindow(
                SCContentFilter::alloc(),
                &sc_window,
            );
            let frame = sc_window.frame();
            let point_pixel_scale = f64::from(filter.pointPixelScale());
            let (pixel_w, pixel_h) =
                display_pixel_size(frame.size.width, frame.size.height, point_pixel_scale, 1.0)
                    .ok_or_else(|| "window reported an empty size".to_owned())?;
            let config = SCStreamConfiguration::new();
            config.setWidth(pixel_w as usize);
            config.setHeight(pixel_h as usize);
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            config.setShowsCursor(false);
            config.setIgnoreShadowsSingleWindow(true);
            config.setScalesToFit(false);
            config.setCaptureResolution(SCCaptureResolutionType::Best);
            start_screenshot(&filter, &config)
        };
        wait_screenshot(rx, Instant::now() + CAPTURE_TIMEOUT)
    }

    /// Shared frame slot and stream-stop notification for a running `SCStream`.
    #[derive(Default)]
    struct StreamState {
        /// The newest frame and its generation, counting up from 1.
        latest: Option<(u64, Arc<NativeFrame>)>,
        stopped: Option<String>,
    }

    struct StreamShared {
        state: Mutex<StreamState>,
        ready: Condvar,
    }

    impl StreamShared {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(StreamState::default()),
                ready: Condvar::new(),
            })
        }

        fn push(&self, frame: NativeFrame) {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let was_empty = state.latest.is_none();
            let generation = state
                .latest
                .as_ref()
                .map_or(1, |(generation, _)| generation + 1);
            state.latest = Some((generation, Arc::new(frame)));
            if was_empty {
                self.ready.notify_all();
            }
        }

        fn mark_stopped(&self, reason: String) {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if state.stopped.is_none() {
                state.stopped = Some(reason);
            }
            self.ready.notify_all();
        }
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "GrabItScreenStreamOutput"]
        #[ivars = Arc<StreamShared>]
        struct StreamOutput;

        unsafe impl NSObjectProtocol for StreamOutput {}

        unsafe impl SCStreamOutput for StreamOutput {
            #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
            unsafe fn stream_did_output_sample_buffer_of_type(
                &self,
                _stream: &SCStream,
                sample_buffer: &CMSampleBuffer,
                kind: SCStreamOutputType,
            ) {
                if kind != SCStreamOutputType::Screen {
                    return;
                }
                let status = unsafe { raw_frame_status(sample_buffer) };
                match frame_decision(status) {
                    FrameDecision::Accept => {
                        if let Some(frame) = unsafe { sample_buffer_to_bgra(sample_buffer) } {
                            self.ivars().push(frame);
                        }
                    }
                    FrameDecision::Ignore => {}
                    FrameDecision::Stopped => {
                        self.ivars()
                            .mark_stopped("ScreenCaptureKit stream stopped".to_owned());
                    }
                }
            }
        }

        unsafe impl SCStreamDelegate for StreamOutput {
            #[unsafe(method(stream:didStopWithError:))]
            unsafe fn stream_did_stop_with_error(&self, _stream: &SCStream, error: &NSError) {
                self.ivars()
                    .mark_stopped(error.localizedDescription().to_string());
            }
        }
    );

    impl StreamOutput {
        fn new(shared: Arc<StreamShared>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(shared);
            // SAFETY: standard `NSObject` init after setting ivars.
            unsafe { msg_send![super(this), init] }
        }
    }

    /// A live ScreenCaptureKit video stream for one region of one display,
    /// stopped cleanly on drop.
    pub struct VideoStream {
        stream: Retained<SCStream>,
        _output: Retained<StreamOutput>,
        _queue: DispatchRetained<DispatchQueue>,
        shared: Arc<StreamShared>,
        running: bool,
    }

    impl VideoStream {
        /// Starts a ScreenCaptureKit video stream of `region` on `display_id`
        /// at up to `fps` frames per second, waiting for the first frame.
        pub fn start(
            display_id: u32,
            region: RegionConfig,
            fps: u32,
            show_cursor: bool,
        ) -> Result<Self, String> {
            if !stream_available() {
                return Err("ScreenCaptureKit requires macOS 12.3 or later".to_owned());
            }
            let content = shareable_content(true, true)?;
            let sc_display = find_display(&content, display_id)
                .ok_or_else(|| format!("display {display_id} was not in shareable content"))?;
            let empty_windows = NSArray::<SCWindow>::new();
            let source_rect = CGRect {
                origin: CGPoint {
                    x: region.source_x,
                    y: region.source_y,
                },
                size: CGSize {
                    width: region.source_width,
                    height: region.source_height,
                },
            };
            let shared = StreamShared::new();
            let output = StreamOutput::new(Arc::clone(&shared));
            let queue = DispatchQueue::new("grab-it-sc-video", DispatchQueueAttr::SERIAL);

            // SAFETY: macOS 12.3+ verified above; all properties used before
            // the macOS 14 check were introduced in macOS 12.3.
            let stream = unsafe {
                let filter = SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &sc_display,
                    &empty_windows,
                );
                let config = SCStreamConfiguration::new();
                config.setSourceRect(source_rect);
                config.setWidth(region.pixel_width as usize);
                config.setHeight(region.pixel_height as usize);
                config.setPixelFormat(kCVPixelFormatType_32BGRA);
                config.setShowsCursor(show_cursor);
                config.setMinimumFrameInterval(CMTime::new(1, fps.max(1) as i32));
                config.setQueueDepth(3);
                config.setScalesToFit(false);
                if screenshot_available() {
                    config.setCaptureResolution(SCCaptureResolutionType::Best);
                }

                let delegate_proto = ProtocolObject::<dyn SCStreamDelegate>::from_ref(&*output);
                let stream = SCStream::initWithFilter_configuration_delegate(
                    SCStream::alloc(),
                    &filter,
                    &config,
                    Some(delegate_proto),
                );
                let output_proto = ProtocolObject::<dyn SCStreamOutput>::from_ref(&*output);
                stream
                    .addStreamOutput_type_sampleHandlerQueue_error(
                        output_proto,
                        SCStreamOutputType::Screen,
                        Some(&*queue),
                    )
                    .map_err(|err| err.localizedDescription().to_string())?;
                stream
            };

            let (started_tx, started_rx) = mpsc::channel::<Option<String>>();
            let handler = RcBlock::new(move |error: *mut NSError| {
                let _ = started_tx.send(error_text(error));
            });
            // SAFETY: starts the configured `SCStream`; the handler only sends
            // on a channel.
            unsafe { stream.startCaptureWithCompletionHandler(Some(&*handler)) };

            let mut video = Self {
                stream,
                _output: output,
                _queue: queue,
                shared,
                running: true,
            };

            match started_rx.recv_timeout(START_TIMEOUT) {
                Ok(None) => {}
                Ok(Some(err)) => {
                    video.running = false;
                    return Err(err);
                }
                Err(_) => return Err("ScreenCaptureKit stream did not start".to_owned()),
            }

            if !video.wait_for_frame(FIRST_FRAME_TIMEOUT)? {
                return Err("the display sent no frames".to_owned());
            }
            Ok(video)
        }

        /// Waits up to `timeout` until at least one frame has arrived or the
        /// stream stops with an error.
        pub fn wait_for_frame(&self, timeout: Duration) -> Result<bool, String> {
            let deadline = Instant::now() + timeout;
            let mut state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if state.latest.is_some() {
                    return Ok(true);
                }
                if let Some(err) = &state.stopped {
                    return Err(err.clone());
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Ok(false);
                }
                let (next, _) = self
                    .shared
                    .ready
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|p| p.into_inner());
                state = next;
            }
        }

        /// Returns the most recent frame, in native BGRA, with its generation,
        /// or an error if the stream has stopped.
        pub fn latest(&self) -> Result<(u64, Arc<NativeFrame>), String> {
            let state = self.shared.state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(err) = &state.stopped {
                return Err(format!("the display stopped sending frames: {err}"));
            }
            state
                .latest
                .as_ref()
                .map(|(generation, frame)| (*generation, Arc::clone(frame)))
                .ok_or_else(|| "the display stopped sending frames".to_owned())
        }
    }

    impl Drop for VideoStream {
        fn drop(&mut self) {
            if !self.running {
                return;
            }
            let (stopped_tx, stopped_rx) = mpsc::channel::<()>();
            let handler = RcBlock::new(move |_error: *mut NSError| {
                let _ = stopped_tx.send(());
            });
            // SAFETY: stops the running stream and waits briefly so no
            // callbacks outlive our output delegate.
            unsafe {
                self.stream
                    .stopCaptureWithCompletionHandler(Some(&*handler));
            }
            let _ = stopped_rx.recv_timeout(STOP_TIMEOUT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn monitor(x: i32, y: i32, width: u32, height: u32, scale_factor: f64) -> MonitorInfo {
        MonitorInfo {
            index: 0,
            name: "Display".into(),
            x,
            y,
            width,
            height,
            scale_factor,
            is_primary: true,
        }
    }

    #[test]
    fn bgra_rows_decode_packed_and_preserve_alpha() {
        // 2x2 packed BGRA (pitch = 8), including semi-transparent alpha for windows.
        let bgra = [
            10, 20, 30, 255, 40, 50, 60, 128, // row 0
            70, 80, 90, 0, 100, 110, 120, 200, // row 1
        ];
        let img = bgra_rows_to_rgba(&bgra, 2, 2, 8).unwrap();
        assert_eq!(img.dimensions(), (2, 2));
        assert_eq!(img.get_pixel(0, 0), &Rgba([30, 20, 10, 255]));
        assert_eq!(img.get_pixel(1, 0), &Rgba([60, 50, 40, 128]));
        assert_eq!(img.get_pixel(0, 1), &Rgba([90, 80, 70, 0]));
        assert_eq!(img.get_pixel(1, 1), &Rgba([120, 110, 100, 200]));
    }

    #[test]
    fn bgra_rows_skip_iosurface_stride_padding() {
        // 3x2 pixels with 64-byte IOSurface row alignment.
        let pitch = 64;
        let mut raw = vec![0xAA; pitch * 2];
        for y in 0..2 {
            for x in 0..3 {
                let at = y * pitch + x * 4;
                raw[at..at + 4].copy_from_slice(&[(x * 10) as u8, (y * 20) as u8, 250, 255]);
            }
        }
        let img = bgra_rows_to_rgba(&raw, 3, 2, pitch).unwrap();
        assert_eq!(img.dimensions(), (3, 2));
        assert_eq!(img.get_pixel(0, 0), &Rgba([250, 0, 0, 255]));
        assert_eq!(img.get_pixel(2, 1), &Rgba([250, 20, 20, 255]));

        // Final row without trailing padding is still accepted.
        let tight_end = pitch + 3 * 4;
        let img_tight = bgra_rows_to_rgba(&raw[..tight_end], 3, 2, pitch).unwrap();
        assert_eq!(img_tight, img);
    }

    #[test]
    fn bgra_rows_reject_invalid_dimensions_pitch_or_length() {
        let data = vec![0u8; 64];
        assert!(bgra_rows_to_rgba(&data, 0, 2, 16).is_none());
        assert!(bgra_rows_to_rgba(&data, 2, 0, 16).is_none());
        // Pitch smaller than width * 4.
        assert!(bgra_rows_to_rgba(&data, 4, 2, 12).is_none());
        // Buffer shorter than required rows.
        assert!(bgra_rows_to_rgba(&data[..19], 2, 2, 16).is_none());
        // Overflow in width * 4 or pitch * height.
        assert!(bgra_rows_to_rgba(&data, u32::MAX, 1, 16).is_none());
    }

    #[test]
    fn region_config_uses_top_left_display_local_points() {
        // 5K Retina built-in display: 2056x1329 pts at 2x -> 4112x2658 px.
        let retina = monitor(0, 0, 2056, 1329, 2.0);
        let cfg = region_config(
            &retina,
            Rect {
                x: 200,
                y: 100,
                width: 800,
                height: 600,
            },
        )
        .unwrap();
        assert_eq!(cfg.source_x, 100.0);
        assert_eq!(cfg.source_y, 50.0);
        assert_eq!(cfg.source_width, 400.0);
        assert_eq!(cfg.source_height, 300.0);
        assert_eq!((cfg.pixel_width, cfg.pixel_height), (800, 600));

        // Odd pixel coordinates map to exact half-point coordinates.
        let odd = region_config(
            &retina,
            Rect {
                x: 201,
                y: 101,
                width: 801,
                height: 601,
            },
        )
        .unwrap();
        assert_eq!(odd.source_x, 100.5);
        assert_eq!(odd.source_y, 50.5);
        assert_eq!(odd.source_width, 400.5);
        assert_eq!(odd.source_height, 300.5);
        assert_eq!((odd.pixel_width, odd.pixel_height), (801, 601));
    }

    #[test]
    fn region_config_handles_secondary_mixed_dpi_and_clipping() {
        // Secondary 1x monitor placed left of and above the primary.
        let secondary = monitor(-1920, -1080, 1920, 1080, 1.0);
        let cfg = region_config(
            &secondary,
            Rect {
                x: 1800,
                y: 1000,
                width: 400,
                height: 200,
            },
        )
        .unwrap();
        // Clipped to 120x80 inside display-local coordinates (not negative).
        assert_eq!(cfg.source_x, 1800.0);
        assert_eq!(cfg.source_y, 1000.0);
        assert_eq!(cfg.source_width, 120.0);
        assert_eq!(cfg.source_height, 80.0);
        assert_eq!((cfg.pixel_width, cfg.pixel_height), (120, 80));

        // Completely outside the display returns None.
        assert!(
            region_config(
                &secondary,
                Rect {
                    x: 2000,
                    y: 0,
                    width: 100,
                    height: 100,
                }
            )
            .is_none()
        );
    }

    #[test]
    fn display_pixel_size_handles_retina_fallback_and_bad_inputs() {
        assert_eq!(
            display_pixel_size(2056.0, 1329.0, 2.0, 1.0),
            Some((4112, 2658))
        );
        assert_eq!(
            display_pixel_size(1920.0, 1080.0, 0.0, 2.0),
            Some((3840, 2160))
        );
        assert_eq!(
            display_pixel_size(1920.0, 1080.0, f64::NAN, -1.0),
            Some((1920, 1080))
        );
        assert_eq!(display_pixel_size(0.0, 1080.0, 2.0, 2.0), None);
        assert_eq!(display_pixel_size(1920.0, f64::NAN, 2.0, 2.0), None);
    }

    #[test]
    fn frame_decision_classifies_sc_frame_status_values() {
        assert_eq!(frame_decision(Some(0)), FrameDecision::Accept);
        assert_eq!(frame_decision(Some(1)), FrameDecision::Ignore); // Idle
        assert_eq!(frame_decision(Some(2)), FrameDecision::Ignore); // Blank
        assert_eq!(frame_decision(Some(3)), FrameDecision::Ignore); // Suspended
        assert_eq!(frame_decision(Some(4)), FrameDecision::Ignore); // Started
        assert_eq!(frame_decision(Some(5)), FrameDecision::Stopped);
        assert_eq!(frame_decision(Some(99)), FrameDecision::Ignore);
        assert_eq!(frame_decision(None), FrameDecision::Ignore);
    }

    #[test]
    fn pointer_scaling_tracks_actual_frame_dimensions() {
        assert_eq!(
            scale_pointer_to_frame((100, 50), (800, 600), (800, 600)),
            (100, 50)
        );
        assert_eq!(
            scale_pointer_to_frame((100, 50), (400, 300), (800, 600)),
            (200, 100)
        );
    }
}
