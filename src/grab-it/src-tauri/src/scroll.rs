use crate::stitch::{Axis, Push, Stitcher};
use image::RgbaImage;
use std::sync::{Mutex, OnceLock};
pub fn start_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|p| p.into_inner())
}

#[derive(Debug, PartialEq, Eq)]
pub enum StartError {
    Busy,
    Failed(String),
}
impl From<String> for StartError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}
pub fn ensure_idle(recording: bool, scrolling: bool) -> Result<(), StartError> {
    if recording || scrolling {
        Err(StartError::Busy)
    } else {
        Ok(())
    }
}
const RECORDING: &str = "Stop the recording before you start a scrolling capture.";
fn refuse_during_recording(recording: bool) -> Result<(), StartError> {
    if recording {
        Err(StartError::Failed(RECORDING.to_owned()))
    } else {
        Ok(())
    }
}
pub fn report_start_failure(error: StartError, report: impl FnOnce(&str)) {
    match error {
        StartError::Busy => {
            eprintln!("Grab-it: a recording or scrolling capture is already under way")
        }
        StartError::Failed(message) => report(&message),
    }
}

fn read_interval(by_hand: bool) -> Duration {
    Duration::from_millis(if by_hand { 100 } else { 250 })
}

fn too_fast_after(outcome: Push, by_hand: bool, was: bool) -> bool {
    match outcome {
        Push::Grew | Push::Placed => false,
        Push::Lost => by_hand,
        Push::Still | Push::Blank | Push::Capped => was,
    }
}

const READ_ATTEMPTS: u8 = 4;

#[derive(Debug, PartialEq, Eq)]
enum FailedRead {
    Retry,
    Save,
    Report,
}

fn after_failed_read(failures: u8, joined: bool) -> FailedRead {
    if failures < READ_ATTEMPTS {
        FailedRead::Retry
    } else if joined {
        FailedRead::Save
    } else {
        FailedRead::Report
    }
}

fn bar_state(
    session_id: u64,
    stitch: &Stitcher,
    reason: Option<&str>,
    too_fast: bool,
    saving: bool,
) -> ScrollBarState {
    let mut state = ScrollBarState::new(session_id, stitch.image.dimensions(), stitch.axis);
    state.capped = stitch.capped;
    state.auto_scrolling = reason.is_none();
    state.message = if stitch.capped {
        Some(CAPPED.to_owned())
    } else if too_fast {
        Some(TOO_FAST.to_owned())
    } else {
        reason.map(str::to_owned)
    };
    state.saving = saving;
    state
}

const BY_HAND: &str = "Scroll at a steady pace. Choose Finish at the end.";
const CAPPED: &str = "Reached the 30,000 px limit. Choose Finish to save it.";
const TOO_FAST: &str = "Too fast to join. Scroll back a little.";
const NO_ACCESSIBILITY: &str =
    "Grab-it can't scroll without Accessibility permission. Scroll yourself, then choose Finish.";
const MOUSE_MOVED: &str =
    "You moved the mouse, so you're scrolling now. Keep going, then choose Finish.";
const DID_NOT_SCROLL: &str =
    "This page didn't scroll for Grab-it. Scroll it yourself, then choose Finish.";
const NOT_JOINED: &str =
    "The views stopped lining up. Scroll back a little, carry on slowly, then choose Finish.";
const CANNOT_SCROLL: &str = "Grab-it can't scroll here. Scroll it yourself, then choose Finish.";

struct AutoScroll {
    center: (i32, i32),
    scale: f64,
    reason: Option<&'static str>,
    still_steps: u8,
    blank_steps: u8,
    lost_reads: u8,
    retreats: u8,
    steps: Vec<(i32, i64)>,
    pixels_per_unit: Option<f64>,
    last_amount: i32,
    away: i32,
    most: Option<i32>,
}

const END_AFTER: u8 = 5;
const MAX_BLANK_STEPS: u8 = 40;
const LOST_READS: u8 = 8;
const RETREAT_EVERY: u8 = 2;
const RETREATS: u8 = 2;

#[derive(Debug, PartialEq, Eq)]
enum Turn {
    Scroll,
    Retreat,
    Wait,
    End,
}

impl AutoScroll {
    fn new(center: (i32, i32), allowed: bool, scale: f64) -> Self {
        Self {
            center,
            scale: usable_scale(scale),
            reason: (!allowed).then_some(NO_ACCESSIBILITY),
            still_steps: 0,
            blank_steps: 0,
            lost_reads: 0,
            retreats: 0,
            steps: vec![],
            pixels_per_unit: None,
            last_amount: 0,
            away: 0,
            most: None,
        }
    }
    fn observe_pointer(&mut self, pointer: Option<(i32, i32)>) {
        if self.reason.is_none()
            && pointer.is_some_and(|(x, y)| {
                let dx = f64::from(x) - f64::from(self.center.0);
                let dy = f64::from(y) - f64::from(self.center.1);
                let limit = 8.0 * self.scale;
                dx * dx + dy * dy > limit * limit
            })
        {
            self.reason = Some(MOUSE_MOVED);
        }
    }
    fn after(&mut self, outcome: Push, offset: i64, has_scrolled: bool) -> Turn {
        if self.reason == Some(NOT_JOINED) && matches!(outcome, Push::Grew | Push::Placed) {
            self.reason = Some(BY_HAND);
        }
        if self.reason.is_some() {
            return Turn::Wait;
        }
        match outcome {
            Push::Grew | Push::Placed => {
                self.still_steps = 0;
                self.blank_steps = 0;
                self.measure(offset.abs());
                self.arrived();
                if outcome == Push::Grew {
                    self.retreats = 0;
                }
                Turn::Scroll
            }
            Push::Lost => {
                self.lost_reads += 1;
                let retreats = self.lost_reads.is_multiple_of(RETREAT_EVERY) && self.away > 0;
                if self.lost_reads >= LOST_READS || (retreats && self.retreats > RETREATS) {
                    self.reason = Some(NOT_JOINED);
                    Turn::Wait
                } else if retreats {
                    Turn::Retreat
                } else {
                    Turn::Wait
                }
            }
            Push::Blank if self.blank_steps < MAX_BLANK_STEPS => {
                self.blank_steps += 1;
                self.still_steps = 0;
                self.arrived();
                Turn::Scroll
            }
            Push::Still | Push::Blank => {
                self.still_steps += 1;
                self.arrived();
                if self.still_steps < END_AFTER {
                    Turn::Scroll
                } else if has_scrolled {
                    Turn::End
                } else {
                    self.reason = Some(DID_NOT_SCROLL);
                    Turn::Wait
                }
            }
            Push::Capped => Turn::Wait,
        }
    }
    fn measure(&mut self, offset: i64) {
        if self.away <= 0 || self.lost_reads > 0 {
            return;
        }
        self.steps.push((self.away, offset));
        let measured = offset as f64 / f64::from(self.away);
        if measured >= 1.0 {
            self.pixels_per_unit = Some(self.pixels_per_unit.map_or(measured, |p| p.max(measured)));
        }
    }
    fn arrived(&mut self) {
        self.away = 0;
        self.lost_reads = 0;
    }
    fn scrolled(&mut self, amount: i32) {
        self.last_amount = amount;
        self.away += amount;
    }
    fn next_amount(&self, moving: u32) -> i32 {
        let amount = match self.pixels_per_unit {
            Some(pixels) => (f64::from(moving / 3) / pixels) as i32,
            None => step_amount(moving / 3, self.scale) / 3,
        };
        amount.clamp(1, self.most.unwrap_or(i32::MAX).max(1))
    }
    fn retreat(&mut self) -> i32 {
        if self.away >= self.last_amount {
            self.retreats += 1;
            self.most = Some((self.last_amount / 2).max(1));
        }
        let back = (self.last_amount / 3).clamp(1, self.away.max(1));
        self.away -= back;
        back
    }
    fn expected(&self) -> Option<i64> {
        if self.away <= 0 {
            return None;
        }
        let same = || {
            self.steps
                .iter()
                .filter(|(amount, _)| *amount == self.away)
                .map(|(_, step)| *step)
        };
        let times = |step: i64| same().filter(|each| *each == step).count();
        same().max_by_key(|&step| (times(step), step)).or_else(|| {
            let pixels = self
                .pixels_per_unit
                .unwrap_or_else(|| pixels_per_unit(self.scale));
            Some((pixels * f64::from(self.away)).round() as i64)
        })
    }
    fn wheel(&self, axis: Option<Axis>, reverse: Option<bool>, amount: i32) -> rdev::EventType {
        let amount = i64::from(amount.max(1));
        let delta = if reverse == Some(true) {
            amount
        } else {
            -amount
        };
        if axis == Some(Axis::Horizontal) {
            rdev::EventType::Wheel {
                delta_x: if cfg!(target_os = "macos") {
                    delta
                } else {
                    -delta
                },
                delta_y: 0,
            }
        } else {
            rdev::EventType::Wheel {
                delta_x: 0,
                delta_y: delta,
            }
        }
    }
}

fn usable_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}
fn pixels_per_unit(scale: f64) -> f64 {
    usable_scale(scale)
        * if cfg!(target_os = "macos") {
            1.0
        } else {
            100.0
        }
}
fn step_points(pixels: u32, scale: f64) -> i32 {
    ((f64::from(pixels) / usable_scale(scale)).round() as i32).max(1)
}
fn step_notches(pixels: u32, scale: f64) -> i32 {
    ((f64::from(pixels) / usable_scale(scale) / 100.0).round() as i32).max(1)
}
fn step_amount(pixels: u32, scale: f64) -> i32 {
    if cfg!(target_os = "macos") {
        step_points(pixels, scale)
    } else {
        step_notches(pixels, scale)
    }
}

use crate::rt::AppHandle;
use crate::{
    actions,
    capture::{CaptureMode, Foreground, Rect},
    frames,
    screen::MonitorInfo,
    scroll_bar::{self, ScrollBarState},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::Manager;
#[derive(Default)]
pub struct ScrollState(Mutex<Option<Arc<Control>>>);
struct Control {
    id: u64,
    end: AtomicU8,
    held_back: Mutex<Option<Instant>>,
}
impl Control {
    fn new(id: u64) -> Self {
        Self {
            id,
            end: AtomicU8::new(0),
            held_back: Mutex::new(None),
        }
    }
    fn hold_back(&self, now: Instant) -> bool {
        *self.held_back.lock().unwrap_or_else(|p| p.into_inner()) = Some(now);
        self.end.load(Ordering::SeqCst) == 0
    }
    fn held_back_lately(&self, now: Instant) -> bool {
        self.held_back
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some_and(|at| now.saturating_duration_since(at) < HELD_BACK_SHOWN)
    }
}
const HELD_BACK_SHOWN: Duration = Duration::from_secs(5);
const HELD_BACK: &str = "Finish or cancel this scrolling capture before you start another capture.";
const STILL_SAVING: &str = "The scrolling capture is still being saved. Try again when it is done.";
fn state_lock(state: &ScrollState) -> std::sync::MutexGuard<'_, Option<Arc<Control>>> {
    state.0.lock().unwrap_or_else(|p| p.into_inner())
}
pub fn active(app: &AppHandle) -> bool {
    state_lock(&app.state::<ScrollState>()).is_some()
}
pub fn holds_back_another(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<ScrollState>() else {
        return false;
    };
    let Some(control) = state_lock(&state).clone() else {
        return false;
    };
    if !control.hold_back(Instant::now()) {
        actions::report_failure(app, STILL_SAVING);
    }
    true
}
#[cfg(test)]
pub(crate) fn seed_running(app: &AppHandle) -> impl Fn() -> bool {
    let control = Arc::new(Control::new(1));
    *state_lock(&app.state::<ScrollState>()) = Some(control.clone());
    move || {
        control.end.load(Ordering::SeqCst) == 0
            && control
                .held_back
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
                .is_some()
    }
}
#[tauri::command]
#[specta::specta]
pub fn scroll_done(app: AppHandle, session_id: u64) {
    end(&app, session_id, 1);
}
#[tauri::command]
#[specta::specta]
pub fn scroll_cancel(app: AppHandle, session_id: u64) {
    end(&app, session_id, 2);
}
pub fn cancel_running(app: &AppHandle) {
    let Some(state) = app.try_state::<ScrollState>() else {
        return;
    };
    cancel(state_lock(&state).as_deref());
}
pub fn finish_running(app: &AppHandle) {
    let Some(state) = app.try_state::<ScrollState>() else {
        return;
    };
    if let Some(control) = state_lock(&state).as_deref() {
        finish_control(control);
    }
}
fn finish_control(control: &Control) {
    let _ = control
        .end
        .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst);
}
fn cancel(control: Option<&Control>) {
    if let Some(c) = control {
        let _ = c
            .end
            .compare_exchange(0, 2, Ordering::SeqCst, Ordering::SeqCst);
    }
}
fn end(app: &AppHandle, id: u64, action: u8) {
    if let Some(c) = state_lock(&app.state::<ScrollState>())
        .as_ref()
        .filter(|c| c.id == id)
    {
        let _ = c
            .end
            .compare_exchange(0, action, Ordering::SeqCst, Ordering::SeqCst);
    }
}
#[cfg(any(target_os = "windows", test))]
fn desktop_pointer_target(monitor: (i32, i32), offset: (i32, i32)) -> (i32, i32) {
    (monitor.0 + offset.0, monitor.1 + offset.1)
}

fn place_pointer(monitor: &MonitorInfo, offset: (i32, i32)) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let (x, y) = desktop_pointer_target((monitor.x, monitor.y), offset);
        unsafe { windows::Win32::UI::WindowsAndMessaging::SetCursorPos(x, y) }
            .map_err(|error| error.to_string())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let scale = if cfg!(target_os = "macos") {
            monitor.scale_factor
        } else {
            1.0
        };
        rdev::simulate(&rdev::EventType::MouseMove {
            x: monitor.x as f64 + offset.0 as f64 / scale,
            y: monitor.y as f64 + offset.1 as f64 / scale,
        })
        .map_err(|error| format!("{error:?}"))
    }
}

fn post_wheel(event: &rdev::EventType) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use objc2_core_graphics::{
            CGEvent, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGScrollEventUnit,
        };
        let rdev::EventType::Wheel { delta_x, delta_y } = *event else {
            return Err("not a wheel event".into());
        };
        let (Ok(delta_x), Ok(delta_y)) = (i32::try_from(delta_x), i32::try_from(delta_y)) else {
            return Err("scroll step out of range".into());
        };
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState)
            .ok_or("could not create an event source")?;
        let scroll = CGEvent::new_scroll_wheel_event2(
            Some(&source),
            CGScrollEventUnit::Pixel,
            2,
            delta_y,
            delta_x,
            0,
        )
        .ok_or("could not create a scroll event")?;
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&scroll));
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        rdev::simulate(event).map_err(|error| format!("{error:?}"))
    }
}

pub fn start(
    app: &AppHandle,
    monitor: &MonitorInfo,
    rect: Rect,
    image_size: (u32, u32),
    foreground: Foreground,
    automatic: bool,
) -> Result<(), StartError> {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return Err(StartError::Failed(
            "scrolling capture is unavailable on Wayland".into(),
        ));
    }
    let _gate = start_lock();
    refuse_during_recording(crate::record::session(app).is_some())?;
    ensure_idle(false, active(app))?;
    static IDS: AtomicU64 = AtomicU64::new(1);
    let control = Arc::new(Control::new(IDS.fetch_add(1, Ordering::Relaxed)));
    *state_lock(&app.state::<ScrollState>()) = Some(control.clone());
    crate::hotkeys::hold_scroll_keys(app);
    let handle = app.clone();
    let monitor = monitor.clone();
    let spawned = std::thread::Builder::new()
        .name("grab-it-scroll".into())
        .spawn(move || {
            let result = (|| -> Result<(), String> {
                std::thread::sleep(Duration::from_millis(250));
                let allowed = automatic && crate::permissions::accessibility_trusted();
                let center = ((rect.width / 2) as i32, (rect.height / 2) as i32);
                let mut auto = AutoScroll::new(center, allowed, monitor.scale_factor);
                if !automatic {
                    auto.reason = Some(BY_HAND);
                }
                if allowed {
                    if place_pointer(&monitor, (rect.x + center.0, rect.y + center.1)).is_err() {
                        auto.reason = Some(CANNOT_SCROLL);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                let mut source = frames::open(&monitor, rect, 10, false)?;
                let mut synchronous = frames::open_synchronous(&monitor, rect)?;
                let first = grab_clean(
                    source.as_mut(),
                    synchronous.as_mut(),
                    true,
                    || Ok(()),
                    || Ok(()),
                )?;
                auto.observe_pointer(first.pointer);
                let mut stitch = Stitcher::new(first.image);
                let mut too_fast = false;
                let state = |s: &Stitcher, a: &AutoScroll, too_fast: bool, saving: bool| {
                    let mut state = bar_state(control.id, s, a.reason, too_fast, saving);
                    if !saving && control.held_back_lately(Instant::now()) {
                        state.message = Some(HELD_BACK.to_owned());
                    }
                    state.enter_finishes = crate::hotkeys::enter_finishes(&handle);
                    state.preview =
                        scroll_bar::preview_url(&s.image, s.axis, s.reverse == Some(true));
                    state
                };
                let overlaps = scroll_bar::show(
                    &handle,
                    &monitor,
                    rect,
                    image_size,
                    state(&stitch, &auto, too_fast, false),
                )?;
                drop(source);
                source = frames::open(&monitor, rect, 10, false)?;
                let use_buffered;
                (stitch, use_buffered) = if overlaps {
                    (stitch, false)
                } else {
                    let (restarted, _, use_buffered) =
                        restart_stitch(source.as_mut(), synchronous.as_mut())?;
                    (restarted, use_buffered)
                };
                let mut turn = Turn::Scroll;
                let mut scrolled = false;
                let mut failures = 0;
                let mut held_back = false;
                while control.end.load(Ordering::SeqCst) == 0 {
                    std::thread::sleep(read_interval(auto.reason.is_some()));
                    if !scroll_bar::is_open(&handle) {
                        control.end.store(2, Ordering::SeqCst);
                        break;
                    }
                    if control.end.load(Ordering::SeqCst) != 0 {
                        break;
                    }
                    let was_held_back = held_back;
                    held_back = control.held_back_lately(Instant::now());
                    if held_back != was_held_back {
                        scroll_bar::update(&handle, state(&stitch, &auto, too_fast, false));
                    }
                    if stitch.capped {
                        continue;
                    }
                    let read = if use_buffered {
                        source.grab()
                    } else if overlaps {
                        grab_clean(
                            source.as_mut(),
                            synchronous.as_mut(),
                            true,
                            || hide_bar(&handle),
                            || restore_bar(&handle),
                        )
                    } else {
                        synchronous.grab()
                    };
                    let frame = match read {
                        Ok(frame) => frame,
                        Err(error) => {
                            failures += 1;
                            match after_failed_read(failures, stitch.axis.is_some()) {
                                FailedRead::Retry => continue,
                                FailedRead::Report => return Err(error),
                                FailedRead::Save => {
                                    eprintln!(
                                        "Grab-it: saving the scrolling capture so far: {error}"
                                    );
                                    finish_control(&control);
                                    break;
                                }
                            }
                        }
                    };
                    failures = 0;
                    let old_reason = auto.reason;
                    let old_too_fast = too_fast;
                    auto.observe_pointer(frame.pointer);
                    let hint = auto
                        .expected()
                        .filter(|_| scrolled && auto.reason.is_none())
                        .map(|step| {
                            if stitch.reverse == Some(true) {
                                -step
                            } else {
                                step
                            }
                        });
                    let outcome = stitch.push_with_hint(frame.image, hint);
                    let changed = outcome == Push::Grew;
                    if scrolled || auto.reason.is_some() {
                        turn = auto.after(outcome, stitch.offset, stitch.axis.is_some());
                    }
                    let warns = auto.reason.is_some_and(|reason| reason != NOT_JOINED);
                    too_fast = too_fast_after(outcome, warns, too_fast);
                    if turn == Turn::End {
                        finish_control(&control);
                        break;
                    }
                    if changed || old_reason != auto.reason || old_too_fast != too_fast {
                        scroll_bar::update(&handle, state(&stitch, &auto, too_fast, false));
                    }
                    if matches!(turn, Turn::Scroll | Turn::Retreat)
                        && auto.reason.is_none()
                        && !stitch.capped
                        && control.end.load(Ordering::SeqCst) == 0
                    {
                        let wheel = if turn == Turn::Retreat {
                            let back = auto.retreat();
                            auto.wheel(stitch.axis, Some(stitch.reverse != Some(true)), back)
                        } else {
                            let amount = auto.next_amount(stitch.moving_length());
                            auto.scrolled(amount);
                            auto.wheel(stitch.axis, stitch.reverse, amount)
                        };
                        if post_wheel(&wheel).is_ok() {
                            scrolled = true;
                        } else {
                            auto.reason = Some(CANNOT_SCROLL);
                            scroll_bar::update(&handle, state(&stitch, &auto, too_fast, false));
                        }
                    }
                }
                drop(source);
                if control.end.load(Ordering::SeqCst) == 1 {
                    scroll_bar::update(&handle, state(&stitch, &auto, too_fast, true));
                    actions::finish(
                        &handle,
                        &stitch.image,
                        CaptureMode::Region,
                        &foreground,
                        Some(monitor.scale_factor),
                        None,
                    );
                }
                Ok(())
            })();
            scroll_bar::close(&handle);
            scroll_bar::clear(&handle);
            crate::hotkeys::release_scroll_keys(&handle);
            *state_lock(&handle.state::<ScrollState>()) = None;
            if let Err(e) = result {
                actions::report_failure(&handle, &e);
            }
        });
    if let Err(e) = spawned {
        crate::hotkeys::release_scroll_keys(app);
        *state_lock(&app.state::<ScrollState>()) = None;
        return Err(e.to_string().into());
    }
    Ok(())
}

const SETTLE_TIMEOUT: Duration = Duration::from_millis(500);

fn restart_stitch(
    buffered: &mut dyn frames::FrameSource,
    synchronous: &mut dyn frames::FrameSource,
) -> Result<(Stitcher, RgbaImage, bool), String> {
    let use_buffered = buffered.hides_pointer() && buffered.settle(SETTLE_TIMEOUT);
    let frame = if use_buffered {
        buffered.grab()?
    } else {
        synchronous.grab()?
    };
    Ok((
        Stitcher::new(frame.image.clone()),
        frame.image,
        use_buffered,
    ))
}

fn grab_clean(
    buffered: &mut dyn frames::FrameSource,
    synchronous: &mut dyn frames::FrameSource,
    obscured: bool,
    hide: impl FnOnce() -> Result<(), String>,
    restore: impl FnOnce() -> Result<(), String>,
) -> Result<frames::Grabbed, String> {
    if !obscured {
        return buffered.grab();
    }
    if let Err(error) = hide() {
        let _ = restore();
        return Err(error);
    }
    let grabbed = synchronous.grab();
    let restored = restore();
    match grabbed {
        Err(error) => Err(error),
        Ok(frame) => {
            restored?;
            Ok(frame)
        }
    }
}
fn hide_bar(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(scroll_bar::LABEL) {
        hide_and_wait(
            || crate::windows::hide_unfocused(&window).map_err(|e| e.to_string()),
            || window.is_visible().map_err(|e| e.to_string()),
        )?;
    }
    Ok(())
}
fn hide_and_wait(
    hide: impl FnOnce() -> Result<(), String>,
    mut is_visible: impl FnMut() -> Result<bool, String>,
) -> Result<(), String> {
    hide()?;
    let deadline = Instant::now() + Duration::from_secs(2);
    while is_visible()? {
        if Instant::now() >= deadline {
            return Err("The scrolling capture bar did not hide before the capture".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    Ok(())
}
fn restore_bar(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(scroll_bar::LABEL) {
        crate::windows::show_without_focus(&window).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stitch::tests::frame;
    fn rejected_start_preserves_scroll() {
        let control = Control::new(17);
        let mut bar = Some(ScrollBarState::new(17, (800, 1200), None));
        let before = bar.clone();
        let error = ensure_idle(false, true).unwrap_err();
        report_start_failure(error, |_| bar = None);
        assert_eq!(bar, before);
        assert_eq!(control.end.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn the_bar_says_why_another_capture_was_held_back_for_a_while() {
        let control = Control::new(1);
        let now = Instant::now();
        assert!(!control.held_back_lately(now));
        assert!(control.hold_back(now));
        assert!(control.held_back_lately(now + HELD_BACK_SHOWN / 2));
        assert!(!control.held_back_lately(now + HELD_BACK_SHOWN));
        finish_control(&control);
        assert!(!control.hold_back(now));
    }
    #[test]
    fn windows_pointer_target_preserves_negative_monitor_origins() {
        let target = desktop_pointer_target((-1920, -1080), (300 + 400, 100 + 300));
        assert_eq!(target, (-1220, -680));
        let mut auto = AutoScroll::new((400, 300), true, 1.0);
        auto.observe_pointer(Some((target.0 - (-1920 + 300), target.1 - (-1080 + 100))));
        assert!(auto.reason.is_none());
    }

    #[test]
    fn recording_rejection_preserves_scrolling_bar() {
        rejected_start_preserves_scroll();
    }
    #[test]
    fn second_scroll_rejection_preserves_scrolling_bar() {
        rejected_start_preserves_scroll();
    }
    #[test]
    fn real_start_failures_are_still_reported() {
        let mut reported = None;
        report_start_failure(
            StartError::Failed("capture unavailable".into()),
            |message| reported = Some(message.to_owned()),
        );
        assert_eq!(reported.as_deref(), Some("capture unavailable"));
        assert_eq!(ensure_idle(true, false), Err(StartError::Busy));
        assert_eq!(ensure_idle(false, false), Ok(()));
    }
    #[test]
    fn a_scrolling_capture_refused_by_a_recording_says_why() {
        let mut reported = None;
        report_start_failure(refuse_during_recording(true).unwrap_err(), |message| {
            reported = Some(message.to_owned())
        });
        assert_eq!(reported.as_deref(), Some(RECORDING));
        assert_eq!(refuse_during_recording(false), Ok(()));
    }
    struct TestSource<'a> {
        visible: &'a std::cell::Cell<bool>,
        cached: bool,
        calls: usize,
        fail: bool,
    }
    impl frames::FrameSource for TestSource<'_> {
        fn grab(&mut self) -> Result<frames::Grabbed, String> {
            self.calls += 1;
            if self.fail {
                return Err("grab failed".into());
            }
            let includes_bar = if self.cached {
                true
            } else {
                self.visible.get()
            };
            Ok(frames::Grabbed {
                image: RgbaImage::from_pixel(
                    2,
                    2,
                    image::Rgba([if includes_bar { 255 } else { 0 }, 0, 0, 255]),
                ),
                pointer: None,
            })
        }
    }
    #[test]
    fn initial_and_obscured_grabs_bypass_stale_video_frames() {
        let visible = std::cell::Cell::new(true);
        let mut buffered = TestSource {
            visible: &visible,
            cached: true,
            calls: 0,
            fail: false,
        };
        let mut synchronous = TestSource {
            visible: &visible,
            cached: false,
            calls: 0,
            fail: false,
        };
        for _ in 0..3 {
            let frame = grab_clean(
                &mut buffered,
                &mut synchronous,
                true,
                || {
                    visible.set(false);
                    Ok(())
                },
                || {
                    visible.set(true);
                    Ok(())
                },
            )
            .unwrap();
            assert_eq!(frame.image.get_pixel(0, 0)[0], 0);
            assert!(visible.get());
        }
        assert_eq!(buffered.calls, 0);
        assert_eq!(synchronous.calls, 3);
    }
    #[test]
    fn queued_hide_must_execute_before_synchronous_capture() {
        use std::cell::{Cell, RefCell};
        use std::collections::VecDeque;

        for fail in [false, true] {
            let visible = Cell::new(true);
            let queue = RefCell::new(VecDeque::new());
            let queries = Cell::new(0);
            let mut buffered = TestSource {
                visible: &visible,
                cached: true,
                calls: 0,
                fail: false,
            };
            let mut synchronous = TestSource {
                visible: &visible,
                cached: false,
                calls: 0,
                fail,
            };
            let result = grab_clean(
                &mut buffered,
                &mut synchronous,
                true,
                || {
                    hide_and_wait(
                        || {
                            queue.borrow_mut().push_back(false);
                            assert!(visible.get(), "enqueueing hide must not hide immediately");
                            Ok(())
                        },
                        || {
                            let count = queries.get() + 1;
                            queries.set(count);
                            if count > 1 {
                                visible.set(queue.borrow_mut().pop_front().unwrap());
                            }
                            Ok(visible.get())
                        },
                    )
                },
                || {
                    assert!(!visible.get(), "capture must precede restoring controls");
                    visible.set(true);
                    Ok(())
                },
            );
            if fail {
                assert_eq!(result.err().as_deref(), Some("grab failed"));
            } else {
                assert_eq!(result.unwrap().image.get_pixel(0, 0)[0], 0);
            }
            assert_eq!(queries.get(), 2);
            assert!(queue.borrow().is_empty());
            assert_eq!(buffered.calls, 0);
            assert_eq!(synchronous.calls, 1);
            assert!(visible.get());
        }
    }
    #[test]
    fn controls_are_restored_after_synchronous_capture_failure() {
        let visible = std::cell::Cell::new(true);
        let mut buffered = TestSource {
            visible: &visible,
            cached: true,
            calls: 0,
            fail: false,
        };
        let mut synchronous = TestSource {
            visible: &visible,
            cached: false,
            calls: 0,
            fail: true,
        };
        let result = grab_clean(
            &mut buffered,
            &mut synchronous,
            true,
            || {
                visible.set(false);
                Ok(())
            },
            || {
                visible.set(true);
                Ok(())
            },
        );
        assert_eq!(result.err().as_deref(), Some("grab failed"));
        assert!(visible.get());
        assert_eq!(buffered.calls, 0);
    }
    #[test]
    fn a_failed_hide_never_reads_a_contaminated_frame() {
        let visible = std::cell::Cell::new(true);
        let mut buffered = TestSource {
            visible: &visible,
            cached: true,
            calls: 0,
            fail: false,
        };
        let mut synchronous = TestSource {
            visible: &visible,
            cached: false,
            calls: 0,
            fail: false,
        };
        let result = grab_clean(
            &mut buffered,
            &mut synchronous,
            true,
            || Err("hide failed".into()),
            || Ok(()),
        );
        assert_eq!(result.err().as_deref(), Some("hide failed"));
        assert_eq!(buffered.calls + synchronous.calls, 0);
    }

    struct PageSource {
        offset: u32,
        tint: u8,
        settled: bool,
        draws_pointer: bool,
    }
    impl frames::FrameSource for PageSource {
        fn settle(&mut self, _timeout: Duration) -> bool {
            self.settled
        }
        fn hides_pointer(&self) -> bool {
            !self.draws_pointer
        }
        fn grab(&mut self) -> Result<frames::Grabbed, String> {
            let mut image = frame(Axis::Vertical, self.offset, false);
            let tint = if self.settled { self.tint } else { 3 };
            for pixel in image.pixels_mut() {
                for channel in &mut pixel.0[..3] {
                    *channel = channel.saturating_add(tint);
                }
            }
            Ok(frames::Grabbed {
                image,
                pointer: None,
            })
        }
    }
    #[test]
    fn a_reference_from_the_other_reader_rejects_every_frame() {
        use frames::FrameSource;
        let mut synchronous = PageSource {
            offset: 0,
            tint: 3,
            settled: true,
            draws_pointer: false,
        };
        let mut buffered = PageSource {
            offset: 0,
            tint: 0,
            settled: true,
            draws_pointer: false,
        };
        let mut stitch = Stitcher::new(synchronous.grab().unwrap().image);
        for offset in [10, 20, 30] {
            buffered.offset = offset;
            assert!(!stitch.push(buffered.grab().unwrap().image));
        }
        assert_eq!(stitch.image.height(), 80);
    }
    #[test]
    fn restarting_from_the_buffered_reader_lets_the_capture_grow() {
        use frames::FrameSource;
        let mut buffered = PageSource {
            offset: 0,
            tint: 0,
            settled: true,
            draws_pointer: false,
        };
        let mut synchronous = PageSource {
            offset: 0,
            tint: 3,
            settled: true,
            draws_pointer: false,
        };
        let (mut stitch, previous, use_buffered) =
            restart_stitch(&mut buffered, &mut synchronous).unwrap();
        assert!(use_buffered);
        assert_eq!(previous, frame(Axis::Vertical, 0, false));
        for (offset, height) in [(10, 90), (20, 100), (30, 110)] {
            buffered.offset = offset;
            assert!(stitch.push(buffered.grab().unwrap().image));
            assert_eq!(stitch.image.height(), height);
        }
    }
    #[test]
    fn an_unsettled_buffered_reader_leaves_the_session_synchronous() {
        use frames::FrameSource;
        let mut buffered = PageSource {
            offset: 0,
            tint: 0,
            settled: false,
            draws_pointer: false,
        };
        let mut synchronous = PageSource {
            offset: 0,
            tint: 3,
            settled: true,
            draws_pointer: false,
        };
        let (mut stitch, _, use_buffered) =
            restart_stitch(&mut buffered, &mut synchronous).unwrap();
        assert!(!use_buffered);
        for (offset, height) in [(10, 90), (20, 100)] {
            synchronous.offset = offset;
            assert!(stitch.push(synchronous.grab().unwrap().image));
            assert_eq!(stitch.image.height(), height);
        }
    }
    #[test]
    fn a_reader_that_draws_the_pointer_leaves_the_session_synchronous() {
        use frames::FrameSource;
        let mut buffered = PageSource {
            offset: 0,
            tint: 0,
            settled: true,
            draws_pointer: true,
        };
        let mut synchronous = PageSource {
            offset: 0,
            tint: 3,
            settled: true,
            draws_pointer: false,
        };
        let (_, previous, use_buffered) = restart_stitch(&mut buffered, &mut synchronous).unwrap();
        assert!(!use_buffered);
        assert_eq!(previous, synchronous.grab().unwrap().image);
    }
    #[test]
    fn content_that_moved_but_never_lined_up_is_not_called_unscrolled() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        for _ in 0..3 {
            assert_eq!(auto.after(Push::Lost, 0, false), Turn::Wait);
            assert!(auto.reason.is_none());
        }
        for _ in 3..LOST_READS {
            assert_eq!(auto.after(Push::Lost, 0, false), Turn::Wait);
        }
        assert_eq!(auto.reason, Some(NOT_JOINED));
        assert_eq!(auto.after(Push::Lost, 0, true), Turn::Wait);
        assert_eq!(auto.reason, Some(NOT_JOINED));
        assert_eq!(auto.after(Push::Grew, 30, true), Turn::Wait);
        assert_eq!(auto.reason, Some(BY_HAND));
    }
    #[test]
    fn a_view_that_joins_after_a_few_reads_scrolls_on() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        for _ in 0..3 {
            for _ in 1..LOST_READS {
                assert_eq!(auto.after(Push::Lost, 0, true), Turn::Wait);
            }
            assert_eq!(auto.after(Push::Grew, 300, true), Turn::Scroll);
        }
        assert!(auto.reason.is_none());
    }
    #[test]
    fn a_long_blank_stretch_is_crossed_but_a_blank_end_still_ends() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        for _ in 0..MAX_BLANK_STEPS {
            assert_eq!(auto.after(Push::Blank, 0, true), Turn::Scroll);
        }
        for _ in 1..END_AFTER {
            assert_eq!(auto.after(Push::Blank, 0, true), Turn::Scroll);
        }
        assert_eq!(auto.after(Push::Blank, 0, true), Turn::End);
    }
    #[test]
    fn the_usual_step_is_the_one_seen_most() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        assert_eq!(auto.expected(), None);
        for step in [180, 300, 300, -300, 420] {
            auto.scrolled(3);
            auto.after(Push::Grew, step, true);
        }
        auto.scrolled(3);
        assert_eq!(auto.expected(), Some(300));
    }
    #[test]
    fn a_step_not_taken_before_is_worked_out_from_the_measured_ones() {
        let mut auto = AutoScroll::new((0, 0), true, 2.0);
        auto.scrolled(1);
        let assumed = if cfg!(target_os = "macos") { 2 } else { 200 };
        assert_eq!(auto.expected(), Some(assumed));
        auto.after(Push::Grew, 120, true);
        auto.scrolled(2);
        assert_eq!(auto.expected(), Some(240));
    }
    #[test]
    fn a_step_is_at_most_a_third_of_what_moves_once_it_is_measured() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        let first = auto.next_amount(825);
        assert_eq!(first, if cfg!(target_os = "macos") { 91 } else { 1 });
        auto.scrolled(1);
        auto.after(Push::Grew, 120, true);
        assert_eq!(auto.next_amount(728), 2);
        assert_eq!(auto.next_amount(1440), 4);
        assert_eq!(auto.next_amount(100), 1);
        auto.scrolled(2);
        auto.after(Push::Grew, 90, true);
        assert_eq!(auto.next_amount(728), 2, "a short last step is no measure");
    }
    #[test]
    fn a_lost_view_is_scrolled_back_to_and_then_taken_in_smaller_steps() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        auto.scrolled(1);
        auto.after(Push::Grew, 100, true);
        auto.scrolled(4);
        assert_eq!(auto.after(Push::Lost, 0, true), Turn::Wait);
        assert_eq!(auto.after(Push::Lost, 0, true), Turn::Retreat);
        assert_eq!(auto.retreat(), 1);
        assert_eq!(auto.expected(), Some(300));
        assert_eq!(auto.after(Push::Grew, 300, true), Turn::Scroll);
        assert!(auto.reason.is_none());
        assert_eq!(auto.next_amount(3000), 2);
    }
    #[test]
    fn a_view_that_stays_lost_after_scrolling_back_is_handed_over() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        for _ in 0..=RETREATS {
            auto.scrolled(1);
            assert_eq!(auto.after(Push::Lost, 0, true), Turn::Wait);
            assert_eq!(auto.after(Push::Lost, 0, true), Turn::Retreat);
            assert_eq!(auto.retreat(), 1);
            assert_eq!(auto.expected(), None);
            assert_eq!(auto.after(Push::Still, 0, true), Turn::Scroll);
        }
        auto.scrolled(1);
        auto.after(Push::Lost, 0, true);
        assert_eq!(auto.after(Push::Lost, 0, true), Turn::Wait);
        assert_eq!(auto.reason, Some(NOT_JOINED));
    }
    #[test]
    fn a_screen_that_cannot_be_read_any_more_saves_what_was_joined() {
        for joined in [false, true] {
            assert_eq!(after_failed_read(1, joined), FailedRead::Retry);
            assert_eq!(
                after_failed_read(READ_ATTEMPTS - 1, joined),
                FailedRead::Retry
            );
        }
        assert_eq!(after_failed_read(READ_ATTEMPTS, true), FailedRead::Save);
        assert_eq!(after_failed_read(READ_ATTEMPTS, false), FailedRead::Report);
    }

    #[test]
    fn pointer_threshold_is_radial_and_pause_is_permanent() {
        let mut auto = AutoScroll::new((100, 100), true, 1.0);
        auto.observe_pointer(None);
        auto.observe_pointer(Some((108, 100)));
        assert!(auto.reason.is_none());
        auto.observe_pointer(Some((106, 106)));
        assert!(auto.reason.is_some());
        auto.observe_pointer(Some((100, 100)));
        for _ in 0..10 {
            assert_ne!(auto.after(Push::Still, 0, true), Turn::End);
        }
        assert!(auto.reason.is_some());
    }
    #[test]
    fn too_fast_shows_only_by_hand_until_a_frame_is_placed() {
        assert!(too_fast_after(Push::Lost, true, false));
        assert!(!too_fast_after(Push::Lost, false, false));
        assert!(!too_fast_after(Push::Grew, true, true));
        assert!(!too_fast_after(Push::Placed, true, true));
        assert!(too_fast_after(Push::Still, true, true));
        assert!(!too_fast_after(Push::Still, true, false));
        assert!(too_fast_after(Push::Capped, true, true));
    }
    #[test]
    fn esc_cancels_a_running_session_but_not_one_already_saving() {
        let running = Control {
            id: 1,
            end: AtomicU8::new(0),
            held_back: Mutex::new(None),
        };
        cancel(Some(&running));
        assert_eq!(running.end.load(Ordering::SeqCst), 2);
        let saving = Control {
            id: 2,
            end: AtomicU8::new(1),
            held_back: Mutex::new(None),
        };
        cancel(Some(&saving));
        assert_eq!(saving.end.load(Ordering::SeqCst), 1);
        cancel(None);
    }
    #[test]
    fn the_limit_message_names_the_real_limit() {
        assert_eq!(crate::stitch::MAX_LENGTH, 30_000);
        assert!(CAPPED.contains("30,000 px"));
    }
    #[test]
    fn accessibility_off_says_why_and_hands_scrolling_over() {
        let auto = AutoScroll::new((0, 0), false, 1.0);
        assert_eq!(auto.reason, Some(NO_ACCESSIBILITY));
    }
    #[test]
    fn frames_are_read_faster_by_hand() {
        assert_eq!(read_interval(true), Duration::from_millis(100));
        assert_eq!(read_interval(false), Duration::from_millis(250));
    }
    #[test]
    fn the_bar_says_the_limit_then_too_fast_then_why() {
        let mut stitch = Stitcher::new(frame(Axis::Vertical, 0, false));
        let reason = Some(MOUSE_MOVED);
        let auto = bar_state(1, &stitch, None, false, false);
        assert!(auto.auto_scrolling);
        assert_eq!(auto.message, None);
        assert_eq!((auto.width, auto.height), (24, 80));
        let manual = bar_state(1, &stitch, reason, false, false);
        assert!(!manual.auto_scrolling);
        assert_eq!(manual.message.as_deref(), reason);
        let fast = bar_state(1, &stitch, reason, true, false);
        assert_eq!(fast.message.as_deref(), Some(TOO_FAST));
        stitch.capped = true;
        let capped = bar_state(1, &stitch, None, true, true);
        assert!(capped.capped && capped.saving);
        assert!(capped.auto_scrolling);
        assert_eq!(capped.message.as_deref(), Some(CAPPED));
        let capped_by_hand = bar_state(1, &stitch, reason, false, false);
        assert!(!capped_by_hand.auto_scrolling);
        assert_eq!(capped_by_hand.message.as_deref(), Some(CAPPED));
    }
    #[test]
    fn mouse_moved_is_measured_in_points() {
        let mut auto = AutoScroll::new((100, 100), true, 2.0);
        auto.observe_pointer(Some((116, 100)));
        assert!(auto.reason.is_none());
        auto.observe_pointer(Some((112, 112)));
        assert_eq!(auto.reason, Some(MOUSE_MOVED));
    }
    #[test]
    fn end_requires_five_consecutive_unchanged_wheel_steps() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        for _ in 0..4 {
            assert_ne!(auto.after(Push::Still, 0, true), Turn::End);
        }
        assert_eq!(auto.after(Push::Grew, 30, true), Turn::Scroll);
        for _ in 0..4 {
            assert_ne!(auto.after(Push::Still, 0, true), Turn::End);
        }
        assert_eq!(auto.after(Push::Still, 0, true), Turn::End);
        let mut refused = AutoScroll::new((0, 0), false, 1.0);
        for _ in 0..10 {
            assert_eq!(refused.after(Push::Still, 0, true), Turn::Wait);
        }
    }
    #[test]
    fn never_moved_capture_yields_to_manual_without_saving() {
        let mut auto = AutoScroll::new((0, 0), true, 1.0);
        let first = frame(Axis::Horizontal, 0, false);
        let mut stitch = Stitcher::new(first.clone());
        for _ in 0..4 {
            assert!(!stitch.push(first.clone()));
            assert_ne!(auto.after(Push::Still, 0, stitch.axis.is_some()), Turn::End);
            assert!(auto.reason.is_none());
        }
        assert_ne!(auto.after(Push::Still, 0, stitch.axis.is_some()), Turn::End);
        assert_eq!(auto.reason, Some(DID_NOT_SCROLL));
        assert_eq!(stitch.image, first);
        assert!(stitch.push(frame(Axis::Horizontal, 20, false)));
        for _ in 0..10 {
            assert_ne!(auto.after(Push::Still, 0, stitch.axis.is_some()), Turn::End);
        }
    }
    #[test]
    fn wheel_follows_first_accepted_axis_and_direction() {
        let auto = AutoScroll::new((0, 0), true, 1.0);
        assert!(matches!(
            auto.wheel(None, None, 7),
            rdev::EventType::Wheel {
                delta_x: 0,
                delta_y: -7
            }
        ));
        assert!(matches!(
            auto.wheel(None, None, 0),
            rdev::EventType::Wheel {
                delta_x: 0,
                delta_y: -1
            }
        ));
        for axis in [Axis::Vertical, Axis::Horizontal] {
            for reverse in [false, true] {
                let mut stitch = Stitcher::new(frame(axis, if reverse { 20 } else { 0 }, false));
                assert!(stitch.push(frame(axis, if reverse { 0 } else { 20 }, false)));
                let delta = if reverse { 5 } else { -5 };
                match auto.wheel(stitch.axis, stitch.reverse, 5) {
                    rdev::EventType::Wheel { delta_x, delta_y } => {
                        assert_eq!(
                            (delta_x, delta_y),
                            if axis == Axis::Vertical {
                                (0, delta)
                            } else {
                                (
                                    if cfg!(target_os = "macos") {
                                        delta
                                    } else {
                                        -delta
                                    },
                                    0,
                                )
                            }
                        );
                    }
                    _ => panic!("expected wheel event"),
                }
            }
        }
    }
    #[test]
    fn horizontal_wheel_continues_toward_new_content() {
        let auto = AutoScroll::new((0, 0), true, 1.0);
        for reverse in [false, true] {
            let mut stitch = Stitcher::new(frame(Axis::Horizontal, 20, false));
            let next = if reverse { 0 } else { 40 };
            assert!(stitch.push(frame(Axis::Horizontal, next, false)));
            let rdev::EventType::Wheel { delta_x, delta_y } =
                auto.wheel(stitch.axis, stitch.reverse, 3)
            else {
                panic!("expected horizontal wheel event");
            };
            let moves_right = if cfg!(target_os = "macos") {
                delta_x < 0
            } else {
                delta_x > 0
            };
            assert_eq!(moves_right, !reverse);
            assert_eq!(delta_y, 0);
            assert_eq!(delta_x.abs(), 3);
        }
    }
    #[test]
    fn macos_step_is_in_points() {
        assert_eq!(step_points(600, 2.0), 300);
        assert_eq!(step_points(300, 1.0), 300);
        assert_eq!(step_points(400, 1.5), 267);
        assert_eq!(step_points(1, 2.0), 1);
        assert_eq!(step_points(300, 0.0), 300);
        assert_eq!(step_points(300, f64::NAN), 300);
    }
    #[test]
    fn windows_and_x11_step_is_in_whole_notches() {
        assert_eq!(step_notches(900, 1.0), 9);
        assert_eq!(step_notches(900, 2.0), 5);
        assert_eq!(step_notches(600, 1.5), 4);
        assert_eq!(step_notches(340, 1.0), 3);
        assert_eq!(step_notches(40, 1.0), 1);
        assert_eq!(step_notches(1, 2.0), 1);
        assert_eq!(step_notches(300, 0.0), 3);
    }
    #[test]
    fn step_uses_the_platform_unit() {
        let expected = if cfg!(target_os = "macos") {
            step_points(600, 2.0)
        } else {
            step_notches(600, 2.0)
        };
        assert_eq!(step_amount(600, 2.0), expected);
    }
}
