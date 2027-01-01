use image::RgbaImage;

use crate::{capture::Rect, screen::MonitorInfo};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionConfig {
    pub source_x: f64,
    pub source_y: f64,
    pub source_width: f64,
    pub source_height: f64,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub clipped: Rect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameDecision {
    Accept,
    Ignore,
    Stopped,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn frame_decision(raw_status: Option<isize>) -> FrameDecision {
    match raw_status {
        Some(0) => FrameDecision::Accept,
        Some(5) => FrameDecision::Stopped,
        _ => FrameDecision::Ignore,
    }
}

pub fn usable_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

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
        sync::{Arc, Condvar, Mutex, MutexGuard, mpsc},
        time::{Duration, Instant},
    };

    use block2::RcBlock;
    use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
    use image::RgbaImage;
    use objc2::{
        AllocAnyThread, DefinedClass, define_class, msg_send,
        rc::Retained,
        runtime::{AnyObject, ProtocolObject},
    };
    use objc2_core_foundation::{
        CFDictionary, CFNumber, CFNumberType, CFRetained, CGPoint, CGRect, CGSize,
    };
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption, kCGColorSpaceSRGB};
    use objc2_core_media::{CMSampleBuffer, CMTime};
    use objc2_core_video::{
        CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
        CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
        CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
        kCVPixelFormatType_32BGRA, kCVReturnSuccess,
    };
    use objc2_foundation::{
        NSArray, NSDictionary, NSError, NSNumber, NSObject, NSObjectProtocol,
        NSOperatingSystemVersion, NSProcessInfo, NSString,
    };
    use objc2_screen_capture_kit::{
        SCCaptureResolutionType, SCContentFilter, SCDisplay, SCScreenshotManager,
        SCShareableContent, SCStream, SCStreamConfiguration, SCStreamDelegate, SCStreamErrorCode,
        SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType, SCWindow,
    };

    use super::{
        FrameDecision, RegionConfig, bgra_rows_to_rgba, display_pixel_size, frame_decision,
    };
    use crate::pixel_format::{ColorOrder, NativeFrame};

    const CONTENT_TIMEOUT: Duration = Duration::from_secs(5);
    const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
    const START_TIMEOUT: Duration = Duration::from_secs(5);
    const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(2);
    const STOP_TIMEOUT: Duration = Duration::from_secs(2);

    fn picture_config() -> Retained<SCStreamConfiguration> {
        unsafe {
            let config = SCStreamConfiguration::new();
            config.setPixelFormat(kCVPixelFormatType_32BGRA);
            if screenshot_available() {
                config.setColorSpaceName(kCGColorSpaceSRGB);
            }
            config
        }
    }

    pub fn stream_available() -> bool {
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 12,
            minorVersion: 3,
            patchVersion: 0,
        })
    }

    pub fn screenshot_available() -> bool {
        NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
            majorVersion: 14,
            minorVersion: 0,
            patchVersion: 0,
        })
    }

    struct Handed<T>(T);

    unsafe impl<T> Send for Handed<T> {}

    fn error_text(error: *mut NSError) -> Option<String> {
        unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string())
    }

    unsafe fn sample_buffer_to_image(sample_buffer: &CMSampleBuffer) -> Option<RgbaImage> {
        unsafe { with_locked_bgra(sample_buffer, bgra_rows_to_rgba) }
    }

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
        let data = unsafe { slice::from_raw_parts(base.cast::<u8>(), byte_len) };
        read(data, width, height, pitch)
    }

    unsafe fn raw_frame_status(sample_buffer: &CMSampleBuffer) -> Option<isize> {
        let attachments = unsafe { sample_buffer.sample_attachments_array(false) }?;
        if attachments.count() == 0 {
            return None;
        }
        let dict = unsafe { attachments.value_at_index(0) } as *const CFDictionary;
        if dict.is_null() {
            return None;
        }
        let key: *const c_void = (unsafe { SCStreamFrameInfoStatus } as *const NSString).cast();
        let value = unsafe { (*dict).value(key) } as *const CFNumber;
        if value.is_null() {
            return None;
        }
        let mut raw: isize = 0;
        let ok =
            unsafe { (*value).value(CFNumberType::NSIntegerType, (&mut raw as *mut isize).cast()) };
        ok.then_some(raw)
    }

    fn shareable_content(
        exclude_desktop_windows: bool,
        on_screen_only: bool,
    ) -> Result<Retained<SCShareableContent>, String> {
        let (tx, rx) = mpsc::channel::<Result<Handed<Retained<SCShareableContent>>, String>>();
        let handler = RcBlock::new(
            move |content: *mut SCShareableContent, error: *mut NSError| {
                let content = unsafe { Retained::retain(content) };
                let _ = tx.send(match content {
                    Some(content) => Ok(Handed(content)),
                    None => Err(error_text(error)
                        .unwrap_or_else(|| "could not list shareable content".to_owned())),
                });
            },
        );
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

    fn find_display(content: &SCShareableContent, display_id: u32) -> Option<Retained<SCDisplay>> {
        let displays = unsafe { content.displays() };
        for i in 0..displays.count() {
            let display = displays.objectAtIndex(i);
            if unsafe { display.displayID() } == display_id {
                return Some(display);
            }
        }
        None
    }

    fn find_window(content: &SCShareableContent, window_id: u32) -> Option<Retained<SCWindow>> {
        let windows = unsafe { content.windows() };
        for i in 0..windows.count() {
            let window = windows.objectAtIndex(i);
            if unsafe { window.windowID() } == window_id {
                return Some(window);
            }
        }
        None
    }

    fn protected_windows(content: &SCShareableContent) -> Retained<NSArray<SCWindow>> {
        let protected: Vec<Retained<SCWindow>> = own_protected_window_ids()
            .into_iter()
            .filter_map(|id| find_window(content, id))
            .collect();
        NSArray::from_retained_slice(&protected)
    }

    fn own_protected_window_ids() -> Vec<u32> {
        const SHARING_NONE: i64 = 0;
        let Some(list) = CGWindowListCopyWindowInfo(CGWindowListOption::OptionAll, 0) else {
            return Vec::new();
        };
        let list: &NSArray<NSDictionary<NSString, AnyObject>> =
            unsafe { &*CFRetained::as_ptr(&list).as_ptr().cast() };
        let own = i64::from(std::process::id());
        list.iter()
            .filter_map(|window| {
                let number = |key: &str| {
                    window
                        .objectForKey(&NSString::from_str(key))?
                        .downcast::<NSNumber>()
                        .ok()
                        .map(|number| number.as_i64())
                };
                let hidden = number("kCGWindowOwnerPID") == Some(own)
                    && number("kCGWindowSharingState") == Some(SHARING_NONE);
                number("kCGWindowNumber")
                    .filter(|_| hidden)
                    .and_then(|id| u32::try_from(id).ok())
            })
            .collect()
    }

    unsafe fn start_screenshot(
        filter: &SCContentFilter,
        config: &SCStreamConfiguration,
    ) -> mpsc::Receiver<Result<RgbaImage, String>> {
        let (tx, rx) = mpsc::channel::<Result<RgbaImage, String>>();
        let handler = RcBlock::new(
            move |sample_buffer: *mut CMSampleBuffer, error: *mut NSError| {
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

        let config = picture_config();
        unsafe {
            config.setWidth(pixel_w as usize);
            config.setHeight(pixel_h as usize);
            config.setShowsCursor(false);
            config.setScalesToFit(false);
            config.setCaptureResolution(SCCaptureResolutionType::Best);
        }
        Ok(config)
    }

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

    pub fn capture_display(display_id: u32, fallback_scale: f64) -> Result<RgbaImage, String> {
        let mut results = capture_displays(&[(display_id, fallback_scale)])?;
        results
            .pop()
            .unwrap_or_else(|| Err("no display captured".to_owned()))
    }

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
        let excluded = protected_windows(&content);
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
        let rx = unsafe {
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &sc_display,
                &excluded,
            );
            let config = picture_config();
            config.setSourceRect(source_rect);
            config.setWidth(region.pixel_width as usize);
            config.setHeight(region.pixel_height as usize);
            config.setShowsCursor(false);
            config.setScalesToFit(false);
            config.setCaptureResolution(SCCaptureResolutionType::Best);
            start_screenshot(&filter, &config)
        };
        wait_screenshot(rx, Instant::now() + CAPTURE_TIMEOUT)
    }

    pub fn capture_window(window_id: u32) -> Result<RgbaImage, String> {
        if !screenshot_available() {
            return Err("SCScreenshotManager requires macOS 14 or later".to_owned());
        }
        let content = shareable_content(false, true)?;
        let sc_window = find_window(&content, window_id)
            .ok_or_else(|| format!("window {window_id} was not in shareable content"))?;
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
            let config = picture_config();
            config.setWidth(pixel_w as usize);
            config.setHeight(pixel_h as usize);
            config.setShowsCursor(false);
            config.setIgnoreShadowsSingleWindow(true);
            config.setScalesToFit(false);
            config.setCaptureResolution(SCCaptureResolutionType::Best);
            start_screenshot(&filter, &config)
        };
        wait_screenshot(rx, Instant::now() + CAPTURE_TIMEOUT)
    }

    #[derive(Default)]
    struct StreamState {
        latest: Option<(u64, Arc<NativeFrame>)>,
        stopped: Option<String>,
        stopped_by_user: bool,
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

        fn lock(&self) -> MutexGuard<'_, StreamState> {
            self.state.lock().unwrap_or_else(|p| p.into_inner())
        }

        fn push(&self, frame: NativeFrame) {
            let mut state = self.lock();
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
            let mut state = self.lock();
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
                let shared = self.ivars();
                if error.code() == SCStreamErrorCode::UserStopped.0 {
                    shared.lock().stopped_by_user = true;
                }
                shared.mark_stopped(error.localizedDescription().to_string());
            }
        }
    );

    impl StreamOutput {
        fn new(shared: Arc<StreamShared>) -> Retained<Self> {
            let this = Self::alloc().set_ivars(shared);
            unsafe { msg_send![super(this), init] }
        }
    }

    pub struct VideoStream {
        stream: Retained<SCStream>,
        _output: Retained<StreamOutput>,
        _queue: DispatchRetained<DispatchQueue>,
        shared: Arc<StreamShared>,
        running: bool,
    }

    impl VideoStream {
        pub fn start(
            display_id: u32,
            region: RegionConfig,
            fps: u32,
            show_cursor: bool,
        ) -> Result<Self, String> {
            if !stream_available() {
                return Err("ScreenCaptureKit requires macOS 12.3 or later".to_owned());
            }
            let content = shareable_content(true, false)?;
            let sc_display = find_display(&content, display_id)
                .ok_or_else(|| format!("display {display_id} was not in shareable content"))?;
            let excluded = protected_windows(&content);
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

            let stream = unsafe {
                let filter = SCContentFilter::initWithDisplay_excludingWindows(
                    SCContentFilter::alloc(),
                    &sc_display,
                    &excluded,
                );
                let config = picture_config();
                config.setSourceRect(source_rect);
                config.setWidth(region.pixel_width as usize);
                config.setHeight(region.pixel_height as usize);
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

        pub fn wait_for_frame(&self, timeout: Duration) -> Result<bool, String> {
            let deadline = Instant::now() + timeout;
            let mut state = self.shared.lock();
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

        pub fn stopped_by_user(&self) -> bool {
            self.shared.lock().stopped_by_user
        }

        pub fn latest(&self) -> Result<(u64, Arc<NativeFrame>), String> {
            let state = self.shared.lock();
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
            unsafe {
                self.stream
                    .stopCaptureWithCompletionHandler(Some(&*handler));
            }
            let _ = stopped_rx.recv_timeout(STOP_TIMEOUT);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn pictures_are_asked_for_in_srgb_rather_than_the_colours_of_the_display() {
            let name = unsafe { picture_config().colorSpaceName() };
            assert_eq!(&*name, unsafe { kCGColorSpaceSRGB });
        }

        #[test]
        fn only_stop_sharing_counts_as_stopped_by_the_user() {
            for (code, by_user) in [(-3817, true), (-3821, false), (-3815, false)] {
                let shared = StreamShared::new();
                let output = StreamOutput::new(Arc::clone(&shared));
                let domain = NSString::from_str("com.apple.ScreenCaptureKit.SCStreamErrorDomain");
                let error = NSError::new(code, &domain);
                let stream = NSObject::new();
                shared.mark_stopped("the last sample came first".to_owned());
                let _: () =
                    unsafe { msg_send![&output, stream: &*stream, didStopWithError: &*error] };
                assert_eq!(shared.lock().stopped_by_user, by_user, "{code}");
            }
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
        let bgra = [
            10, 20, 30, 255, 40, 50, 60, 128, 70, 80, 90, 0, 100, 110, 120, 200,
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

        let tight_end = pitch + 3 * 4;
        let img_tight = bgra_rows_to_rgba(&raw[..tight_end], 3, 2, pitch).unwrap();
        assert_eq!(img_tight, img);
    }

    #[test]
    fn bgra_rows_reject_invalid_dimensions_pitch_or_length() {
        let data = vec![0u8; 64];
        assert!(bgra_rows_to_rgba(&data, 0, 2, 16).is_none());
        assert!(bgra_rows_to_rgba(&data, 2, 0, 16).is_none());
        assert!(bgra_rows_to_rgba(&data, 4, 2, 12).is_none());
        assert!(bgra_rows_to_rgba(&data[..19], 2, 2, 16).is_none());
        assert!(bgra_rows_to_rgba(&data, u32::MAX, 1, 16).is_none());
    }

    #[test]
    fn region_config_uses_top_left_display_local_points() {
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
        assert_eq!(cfg.source_x, 1800.0);
        assert_eq!(cfg.source_y, 1000.0);
        assert_eq!(cfg.source_width, 120.0);
        assert_eq!(cfg.source_height, 80.0);
        assert_eq!((cfg.pixel_width, cfg.pixel_height), (120, 80));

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
        assert_eq!(frame_decision(Some(1)), FrameDecision::Ignore);
        assert_eq!(frame_decision(Some(2)), FrameDecision::Ignore);
        assert_eq!(frame_decision(Some(3)), FrameDecision::Ignore);
        assert_eq!(frame_decision(Some(4)), FrameDecision::Ignore);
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
