use std::{
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use tauri::Manager;

use crate::rt::AppHandle;
use crate::{
    record_bar::Display,
    steps_bar::{self, Pill},
};

pub const LABEL: &str = "timer-bar";
const SIZE: (f64, f64) = (340.0, 66.0);
const SHORTEST: Duration = Duration::from_secs(1);
const CLOSE_AHEAD: Duration = Duration::from_millis(150);
const CLOSE_WAIT: Duration = Duration::from_millis(500);

static GENERATION: AtomicU64 = AtomicU64::new(0);
static SKIPPED: AtomicU64 = AtomicU64::new(0);
const SKIP_POLL: Duration = Duration::from_millis(20);
static WINDOW: Mutex<()> = Mutex::new(());

fn begin(generation: &AtomicU64) -> u64 {
    generation.fetch_add(1, Ordering::SeqCst) + 1
}

fn finish(generation: &AtomicU64, countdown: u64) -> bool {
    generation
        .compare_exchange(countdown, countdown + 1, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
}

fn cancel(generation: &AtomicU64) -> u64 {
    generation.fetch_add(1, Ordering::SeqCst) + 1
}

fn skip(generation: &AtomicU64, skipped: &AtomicU64) {
    skipped.store(generation.load(Ordering::SeqCst), Ordering::SeqCst);
}

fn wait_or_skip(skipped: &AtomicU64, countdown: u64, deadline: Instant) -> bool {
    loop {
        if skipped.load(Ordering::SeqCst) == countdown {
            return true;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(SKIP_POLL));
    }
}

pub fn placement(display: &Display) -> ((i32, i32), (u32, u32)) {
    steps_bar::placement_of(SIZE, display)
}

fn route(ends: i64) -> String {
    format!("timerbar?ends={ends}")
}

pub fn counts_down(delay: Duration) -> bool {
    delay >= SHORTEST
}

pub fn after<F>(app: &AppHandle, delay: Duration, run: F)
where
    F: FnOnce(&AppHandle) + Send + 'static,
{
    let app = app.clone();
    if !counts_down(delay) {
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            run(&app);
        });
        return;
    }
    let countdown = begin(&GENERATION);
    std::thread::spawn(move || {
        let ends = Instant::now() + delay;
        let ends_ms = crate::storage::now_ms() + delay.as_millis() as i64;
        show(&app, countdown, ends_ms);
        let closes = ends.checked_sub(CLOSE_AHEAD).unwrap_or(ends);
        let skipped = wait_or_skip(&SKIPPED, countdown, closes);
        if !finish(&GENERATION, countdown) {
            return;
        }
        close(&app, countdown + 1);
        let starts = if skipped {
            Instant::now() + CLOSE_AHEAD
        } else {
            ends
        };
        std::thread::sleep(starts.saturating_duration_since(Instant::now()));
        run(&app);
    });
}

fn show(app: &AppHandle, countdown: u64, ends: i64) {
    let _window = WINDOW
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    replace(
        &GENERATION,
        countdown,
        || destroy_and_wait(app),
        || {
            let Some(display) = steps_bar::pointer_display(app) else {
                eprintln!("Grab-it: no display to show the timed capture pill on");
                return;
            };
            if let Err(err) = create(app, &display, ends) {
                eprintln!("Grab-it: could not show the timed capture pill: {err}");
            }
        },
    );
}

fn replace(generation: &AtomicU64, countdown: u64, destroy: impl FnOnce(), open: impl FnOnce()) {
    if generation.load(Ordering::SeqCst) != countdown {
        return;
    }
    destroy();
    if generation.load(Ordering::SeqCst) != countdown {
        return;
    }
    open();
}

fn create(app: &AppHandle, display: &Display, ends: i64) -> tauri::Result<()> {
    steps_bar::open_pill(
        app,
        Pill {
            label: LABEL,
            route: route(ends),
            title: "Grab-it timed capture",
            size: SIZE,
        },
        display,
        placement(display),
    )
}

fn destroy_and_wait(app: &AppHandle) {
    let Some(window) = app.get_webview_window(LABEL) else {
        return;
    };
    if let Err(err) = window.destroy() {
        eprintln!("Grab-it: could not close the timed capture pill: {err}");
        return;
    }
    let started = Instant::now();
    while app.get_webview_window(LABEL).is_some() && started.elapsed() < CLOSE_WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn close(app: &AppHandle, generation: u64) {
    let _window = WINDOW
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    if let Some(window) = app.get_webview_window(LABEL)
        && let Err(err) = window.destroy()
    {
        eprintln!("Grab-it: could not close the timed capture pill: {err}");
    }
}

#[tauri::command]
#[specta::specta]
pub fn timer_bar_cancel(app: AppHandle) {
    let generation = cancel(&GENERATION);
    std::thread::spawn(move || close(&app, generation));
}

#[tauri::command]
#[specta::specta]
pub fn timer_bar_start_now() {
    skip(&GENERATION, &SKIPPED);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_now_ends_the_current_countdown_early() {
        let generation = AtomicU64::new(0);
        let skipped = AtomicU64::new(0);
        let countdown = begin(&generation);
        skip(&generation, &skipped);
        let began = Instant::now();
        assert!(wait_or_skip(
            &skipped,
            countdown,
            began + Duration::from_secs(60)
        ));
        assert!(began.elapsed() < Duration::from_secs(1));
        assert!(finish(&generation, countdown));
    }

    #[test]
    fn a_countdown_left_alone_waits_to_its_end() {
        let generation = AtomicU64::new(0);
        let skipped = AtomicU64::new(0);
        let countdown = begin(&generation);
        let deadline = Instant::now() + Duration::from_millis(30);
        assert!(!wait_or_skip(&skipped, countdown, deadline));
        assert!(Instant::now() >= deadline);
    }

    #[test]
    fn start_now_for_an_older_countdown_leaves_a_newer_one_alone() {
        let generation = AtomicU64::new(0);
        let skipped = AtomicU64::new(0);
        begin(&generation);
        skip(&generation, &skipped);
        let newer = begin(&generation);
        assert!(!wait_or_skip(&skipped, newer, Instant::now()));
    }
    use crate::record_bar::Area;

    fn display(work: Area, scale: f64) -> Display {
        Display {
            key: "DP-1".into(),
            work,
            scale,
        }
    }

    #[test]
    fn the_pill_opens_at_the_top_centre_of_the_work_area() {
        let work = Area {
            x: 0,
            y: 25,
            width: 1920,
            height: 1055,
        };
        let ((x, y), size) = placement(&display(work, 1.0));
        assert_eq!(size, (340, 66));
        assert_eq!(x, (1920 - 340) / 2);
        assert_eq!(y, 25 + 12);
    }

    #[test]
    fn the_pill_is_sized_and_placed_in_the_display_pixels() {
        let work = Area {
            x: 2560,
            y: 50,
            width: 5120,
            height: 2830,
        };
        let ((x, y), size) = placement(&display(work, 2.0));
        assert_eq!(size, (680, 132));
        assert_eq!(x, 2560 + (5120 - 680) / 2);
        assert_eq!(y, 50 + 24);
    }

    #[test]
    fn the_page_counts_down_to_the_end_time() {
        assert_eq!(route(1_700_000_010_000), "timerbar?ends=1700000010000");
    }

    #[test]
    fn a_countdown_left_alone_finishes() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        assert!(finish(&generation, countdown));
    }

    #[test]
    fn a_cancelled_countdown_does_not_finish() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        cancel(&generation);
        assert!(!finish(&generation, countdown));
    }

    #[test]
    fn a_newer_countdown_replaces_the_older_one() {
        let generation = AtomicU64::new(0);
        let older = begin(&generation);
        let newer = begin(&generation);
        assert!(!finish(&generation, older));
        assert!(finish(&generation, newer));
    }

    #[test]
    fn cancel_after_a_countdown_finished_changes_nothing() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        assert!(finish(&generation, countdown));
        cancel(&generation);
        let next = begin(&generation);
        assert!(finish(&generation, next));
    }

    #[test]
    fn a_stale_countdown_leaves_the_newer_pill_alone() {
        let generation = AtomicU64::new(0);
        let older = begin(&generation);
        let newer = begin(&generation);
        let pills = std::cell::RefCell::new(Vec::new());
        replace(
            &generation,
            newer,
            || pills.borrow_mut().clear(),
            || pills.borrow_mut().push(newer),
        );
        let mut destroyed = false;
        let mut opened = false;
        replace(&generation, older, || destroyed = true, || opened = true);
        assert!(!destroyed && !opened);
        assert_eq!(pills.into_inner(), vec![newer]);
    }

    #[test]
    fn a_countdown_cancelled_before_its_pill_opens_touches_no_pill() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        cancel(&generation);
        let mut destroyed = false;
        let mut opened = false;
        replace(
            &generation,
            countdown,
            || destroyed = true,
            || opened = true,
        );
        assert!(!destroyed && !opened);
    }

    #[test]
    fn a_countdown_replaced_while_the_old_pill_closes_opens_none() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        let mut opened = false;
        replace(
            &generation,
            countdown,
            || {
                begin(&generation);
            },
            || opened = true,
        );
        assert!(!opened);
    }

    #[test]
    fn a_current_countdown_swaps_the_pill() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        let steps = std::cell::RefCell::new(Vec::new());
        replace(
            &generation,
            countdown,
            || steps.borrow_mut().push("destroy"),
            || steps.borrow_mut().push("open"),
        );
        assert_eq!(steps.into_inner(), vec!["destroy", "open"]);
    }

    #[test]
    fn a_countdown_finishes_only_once() {
        let generation = AtomicU64::new(0);
        let countdown = begin(&generation);
        assert!(finish(&generation, countdown));
        assert!(!finish(&generation, countdown));
    }
}
