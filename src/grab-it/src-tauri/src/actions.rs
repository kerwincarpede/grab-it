use std::time::Duration;

use chrono::Local;
use image::RgbaImage;
use tauri::{Emitter, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::rt::AppHandle;
use crate::{
    ai::{self, AiError},
    capture::{self, CaptureMeta, CaptureMode, CapturedPointer, Foreground, SavedCapture},
    codes::{self, Code},
    commands::{SettingsState, lock},
    file_clipboard,
    media::SaveDestination,
    ocr, overlay,
    overlay::Intent,
    permissions, pointer,
    quick::{self, QuickItem, TextTidy},
    record, screen,
    settings::AfterCapture,
    tidy::{self, Tidied},
    windows,
};

pub const CAPTURE_SAVED_EVENT: &str = "capture-saved";
pub const CAPTURE_KEPT_EVENT: &str = "capture-kept";
pub const CAPTURE_FAILED_EVENT: &str = "capture-failed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Region,
    Window,
    Screen,
    Monitor(usize),
    Repeat,
    Text,
    Colour,
    Record,
    AllInOne,
    Steps,
    Scroll,
}

impl Action {
    pub fn mode(self) -> CaptureMode {
        match self {
            Self::Region
            | Self::Repeat
            | Self::Text
            | Self::Colour
            | Self::Record
            | Self::AllInOne
            | Self::Scroll => CaptureMode::Region,
            Self::Steps => CaptureMode::Window,
            Self::Window => CaptureMode::Window,
            Self::Screen => CaptureMode::Screen,
            Self::Monitor(_) => CaptureMode::Monitor,
        }
    }

    fn stops_recording(self) -> bool {
        matches!(self, Self::Record | Self::AllInOne)
    }

    fn chooser(self, region_toolbar: bool) -> bool {
        match self {
            Self::AllInOne | Self::Scroll => true,
            Self::Region => region_toolbar,
            _ => false,
        }
    }

    fn choice(self, region_toolbar: bool) -> Option<overlay::Choice> {
        let (intent, mode) = match self {
            Self::Scroll => (Intent::Scroll, None),
            Self::Region if region_toolbar => (Intent::Capture, Some(CaptureMode::Region)),
            _ => return None,
        };
        Some(overlay::Choice {
            intent: Some(intent),
            mode,
            delay_seconds: None,
            scroll_by_hand: None,
        })
    }

    fn intent(self) -> Intent {
        match self {
            Self::Text => Intent::Text,
            Self::Colour => Intent::Colour,
            Self::Record => Intent::Record,
            _ => Intent::Capture,
        }
    }
}

#[cfg(target_os = "linux")]
const SCROLL_ON_WAYLAND: &str =
    "Scrolling capture is not available on Wayland yet: apps cannot scroll other windows there.";
fn scroll_available() -> Result<(), &'static str> {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return Err(SCROLL_ON_WAYLAND);
    }
    Ok(())
}

pub fn start_after(app: &AppHandle, action: Action, delay: Duration) {
    crate::timer_bar::after(app, delay, move |app| {
        if !crate::timer_bar::counts_down(delay) || !overlay::timed_capture_blocked(app) {
            start(app, action);
        }
    });
}

pub fn start(app: &AppHandle, action: Action) {
    dispatch(app, action, false);
}

pub fn start_from_hotkey(app: &AppHandle, action: Action) {
    dispatch(app, action, action == Action::AllInOne);
}

fn releases_tick_hold(action: Action, toggle_chooser: bool) -> bool {
    !(toggle_chooser && action == Action::AllInOne)
}

fn dispatch(app: &AppHandle, action: Action, toggle_chooser: bool) {
    let released = releases_tick_hold(action, toggle_chooser) && overlay::release_tick_hold(app);
    if action == Action::Steps {
        crate::steps::toggle(app, crate::steps::Trigger::Keys);
        return;
    }
    if action.stops_recording() && record::stop(app) {
        return;
    }
    if overlay::is_open(app) {
        overlay::clear_stale(app);
    }
    if toggle_chooser && overlay::cancel_chooser(app) {
        return;
    }
    if crate::scroll::holds_back_another(app) {
        return;
    }
    if action == Action::Scroll
        && let Err(message) = scroll_available()
    {
        report_failure(app, message);
        return;
    }
    if action == Action::Record && crate::steps::is_running() {
        report_failure(app, record::STEPS_RUNNING);
        return;
    }
    if !permissions::ensure_screen_capture(app) {
        return;
    }
    if overlay::is_open(app) {
        return;
    }

    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() && !crate::portal::crops_itself(action) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            let mode = action.mode();
            if action == Action::Repeat {
                report_failure(
                    &app,
                    "Repeat last region is not available on Wayland; capture a region instead.",
                );
                return;
            }
            if action == Action::Record {
                report_failure(
                    &app,
                    "Recording is not available on Wayland yet: only the desktop may read the screen there.",
                );
                return;
            }
            let hiding = app.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || quick::hide_for_capture(&hiding))
                .await;
            if action == Action::Colour {
                match crate::portal::pick_colour().await {
                    Ok(Some(rgb)) => finish_colour(&app, rgb),
                    Ok(None) => {}
                    Err(err) => report_failure(&app, &err),
                }
                return;
            }
            match crate::portal::screenshot(&app, mode).await {
                Ok(Some(image)) if action == Action::Text => {
                    std::thread::spawn(move || finish_text(&app, &image));
                }
                Ok(Some(image)) => finish(&app, &image, mode, &Foreground::default(), None, None),
                Ok(None) => {}
                Err(err) => report_failure(&app, &err),
            }
        });
        return;
    }

    enum CaptureJob {
        Overlay(u64),
        Repeat,
        Screen,
        Monitor(usize),
    }
    let region_toolbar = lock(&app.state::<SettingsState>())
        .get()
        .preferences
        .region_toolbar;
    let chooser = overlay::lists_windows() && action.chooser(region_toolbar);
    let mode = if overlay::lists_windows() {
        action.mode()
    } else {
        CaptureMode::Region
    };
    let restore_region = chooser && action != Action::Region;
    let choice = action.choice(region_toolbar);
    let job = match action {
        Action::Region
        | Action::Window
        | Action::Text
        | Action::Colour
        | Action::Record
        | Action::AllInOne
        | Action::Scroll => {
            let Some(id) = overlay::begin(app, chooser) else {
                return;
            };
            CaptureJob::Overlay(id)
        }
        Action::Repeat => CaptureJob::Repeat,
        Action::Screen => CaptureJob::Screen,
        Action::Monitor(index) => CaptureJob::Monitor(index),
        Action::Steps => return,
    };
    let app = app.clone();
    std::thread::spawn(move || {
        quick::hide_for_capture(&app);
        if released {
            std::thread::sleep(overlay::OFF_SCREEN_WAIT);
        }
        let result = match job {
            CaptureJob::Overlay(id) => overlay::open(
                &app,
                mode,
                action.intent(),
                chooser,
                restore_region,
                choice,
                id,
            ),
            CaptureJob::Repeat => {
                let foreground = screen::foreground();
                overlay::capture_last_region(&app).map(|(image, scale, pointer)| {
                    finish(
                        &app,
                        &image,
                        CaptureMode::Region,
                        &foreground,
                        Some(scale),
                        pointer,
                    )
                })
            }
            CaptureJob::Screen => {
                let (foreground, snapshot, captured) = std::thread::scope(|scope| {
                    let fg = scope.spawn(screen::foreground);
                    let snapshot = pointer::snapshot();
                    let captured = screen::capture_all_with_monitors();
                    (fg.join().unwrap_or_default(), snapshot, captured)
                });
                captured.map(|(image, monitors)| {
                    let scale = capture::stitched_scale(
                        monitors.iter().map(|monitor| monitor.scale_factor),
                    );
                    let pointer = snapshot.as_ref().and_then(|snapshot| {
                        snapshot.place_on_desktop(&monitors, image.dimensions())
                    });
                    finish(
                        &app,
                        &image,
                        CaptureMode::Screen,
                        &foreground,
                        scale,
                        pointer,
                    )
                })
            }
            CaptureJob::Monitor(index) => {
                let (foreground, snapshot, captured) = std::thread::scope(|scope| {
                    let fg = scope.spawn(screen::foreground);
                    let snapshot = pointer::snapshot();
                    let captured = screen::capture_monitor_with_info(index);
                    (fg.join().unwrap_or_default(), snapshot, captured)
                });
                captured.map(|(image, monitor)| {
                    let pointer = snapshot.as_ref().and_then(|snapshot| {
                        snapshot.place_on_monitor(&monitor, image.dimensions(), None)
                    });
                    finish(
                        &app,
                        &image,
                        CaptureMode::Monitor,
                        &foreground,
                        Some(monitor.scale_factor),
                        pointer,
                    )
                })
            }
        };
        if let Err(err) = result {
            report_failure(&app, &err);
        }
    });
}

pub(crate) fn monitor_scale(index: Option<usize>) -> Option<f64> {
    let monitors = screen::monitors().ok()?;
    match index {
        Some(index) => monitors.get(index).map(|monitor| monitor.scale_factor),
        None => capture::stitched_scale(monitors.iter().map(|monitor| monitor.scale_factor)),
    }
}

pub fn finish(
    app: &AppHandle,
    image: &RgbaImage,
    mode: CaptureMode,
    foreground: &Foreground,
    scale_factor: Option<f64>,
    pointer: Option<CapturedPointer>,
) {
    let (preferences, show_pointer) = {
        let state = app.state::<SettingsState>();
        let store = lock(&state);
        let settings = store.get();
        (
            settings.preferences.clone(),
            settings.editor.show_pointer.unwrap_or(false),
        )
    };
    let shot = Capture {
        image,
        mode,
        foreground,
        scale_factor,
        pointer,
    };
    let destination = SaveDestination::current(app);
    let mut note = None;
    let saved = save(
        &destination,
        shot,
        preferences.copy_to_clipboard,
        show_pointer,
        |saved, meta, bytes| {
            note = crate::library::record_capture_image(app, &saved.path, image, meta, bytes);
        },
        |image, png| file_clipboard::copy_image_with_png(app, image, png),
    );
    match saved {
        Ok((saved, copied)) => {
            let _ = app.emit(CAPTURE_SAVED_EVENT, &saved);
            let _ = app.emit(CAPTURE_KEPT_EVENT, copied);
            let noted = note.is_some();
            let item = QuickItem::capture(&saved.path, image.dimensions(), copied).noted(note);
            match preferences.after_capture {
                AfterCapture::QuickAccess => {
                    quick::show(app, item);
                }
                AfterCapture::Editor => {
                    if noted {
                        quick::show(app, item);
                    } else {
                        quick::remember(app, item);
                    }
                    if let Err(err) = windows::show_editor(app, &saved.path) {
                        eprintln!("Grab-it: saved, but could not open the editor: {err}");
                    }
                }
                AfterCapture::Nothing if noted => {
                    quick::show(app, item);
                }
                AfterCapture::Nothing => quick::remember(app, item),
            }
        }
        Err(err) => report_failure(app, &err),
    }
}

struct Capture<'a> {
    image: &'a RgbaImage,
    mode: CaptureMode,
    foreground: &'a Foreground,
    scale_factor: Option<f64>,
    pointer: Option<CapturedPointer>,
}

fn save(
    destination: &SaveDestination,
    shot: Capture<'_>,
    copy: bool,
    show_pointer: bool,
    record: impl FnOnce(&SavedCapture, &CaptureMeta, u64),
    write_clipboard: impl FnOnce(&RgbaImage, Option<Vec<u8>>) -> Result<(), String>,
) -> Result<(SavedCapture, bool), String> {
    let Capture {
        image,
        mode,
        foreground,
        scale_factor,
        pointer,
    } = shot;
    let clip_pointer = pointer.clone().filter(|_| show_pointer);
    let copy_with = |png: Option<Vec<u8>>| match &clip_pointer {
        Some(pointer) => write_clipboard(&pointer::with_pointer(image, pointer), None),
        None => write_clipboard(image, png),
    };
    let encoded = capture::save_capture_encoded(
        destination,
        image,
        mode,
        foreground,
        scale_factor,
        pointer,
        Local::now(),
    );
    let (saved, meta, png_bytes) = match encoded {
        Ok(encoded) => encoded,
        Err(err) => {
            return Err(match copy_with(None) {
                Ok(()) => format!(
                    "The capture could not be saved, so it is only on your clipboard. Paste it somewhere to keep it. ({err})"
                ),
                Err(clipboard) => {
                    format!(
                        "The capture could not be saved ({err}) or copied to the clipboard ({clipboard})."
                    )
                }
            });
        }
    };
    record(&saved, &meta, png_bytes.len() as u64);
    if !copy {
        return Ok((saved, false));
    }
    let copied = match copy_with(Some(png_bytes)) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("Grab-it: saved, but {err}");
            false
        }
    };
    Ok((saved, copied))
}

pub fn finish_text(app: &AppHandle, image: &RgbaImage) {
    let working = quick::show(
        app,
        QuickItem::Working {
            message: "Reading text…".into(),
        },
    );
    let found = codes::decode(image);
    if !found.is_empty() {
        let text = ocr::read_now(app, image).map_or_else(
            |err| {
                eprintln!("Grab-it: read a code, but OCR could not read the text: {err}");
                String::new()
            },
            |lines| ocr::lines_text(&lines),
        );
        let outcome = code_outcome(found, &text);
        match file_clipboard::copy_text(app, &outcome.copy) {
            Ok(()) => {
                quick::show(app, outcome.item);
            }
            Err(err) => report_failure(app, &format!("could not copy the code: {err}")),
        }
        return;
    }
    let ai = ai::current_settings(app);
    let tidies = ai.tidies_text();
    let read = match ocr::read_now(app, image) {
        Ok(lines) => ocr::lines_text(&lines),
        Err(err) if tidies => {
            eprintln!("Grab-it: OCR could not read the text, asking AI: {err}");
            String::new()
        }
        Err(err) => return report_failure(app, &format!("could not read the text: {err}")),
    };
    if !tidies {
        if read.trim().is_empty() {
            quick::show(app, no_text_found());
            return;
        }
        match file_clipboard::copy_text(app, &read) {
            Ok(()) => {
                quick::show(app, QuickItem::text(read));
            }
            Err(err) => report_failure(app, &format!("could not copy the text: {err}")),
        }
        return;
    }

    let by = tidy::tidier_name(&ai);
    let shown = if read.trim().is_empty() {
        quick::replace(
            app,
            working,
            QuickItem::Working {
                message: format!("Reading text with {by}…"),
            },
        )
    } else {
        if let Err(err) = file_clipboard::copy_text(app, &read) {
            return report_failure(app, &format!("could not copy the text: {err}"));
        }
        Some(quick::show(
            app,
            QuickItem::read_text(read.clone(), Some(TextTidy::Working { by: by.clone() })),
        ))
    };
    let Some(generation) = shown else {
        return;
    };
    let mut clients = ai::Clients::new(tidy::TIDY_TIMEOUT);
    clients.while_unchanged(app, &ai);
    let tidied = tidy::tidy(&clients, &ai, image, &read);
    let clipboard = app.clipboard().read_text().ok();
    let outcome = tidied_outcome(&read, clipboard.as_deref(), &by, tidied);
    if quick::replace(app, generation, outcome.item).is_none() {
        return;
    }
    if let Err(err) = file_clipboard::copy_tidied_text(app, &read, outcome.copy.as_deref()) {
        eprintln!("Grab-it: could not copy the tidied text: {err}");
    }
}

fn no_text_found() -> QuickItem {
    QuickItem::Notice {
        title: "No text found".into(),
        message: "Try a larger region, or zoom in on small text first.".into(),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct CodeOutcome {
    item: QuickItem,
    copy: String,
}

fn code_outcome(codes: Vec<Code>, text: &str) -> CodeOutcome {
    let text = if text.trim().is_empty() {
        String::new()
    } else {
        text.to_owned()
    };
    CodeOutcome {
        copy: codes::values(&codes),
        item: QuickItem::Code { codes, text },
    }
}

#[derive(Debug, PartialEq, Eq)]
struct TidyOutcome {
    item: QuickItem,
    copy: Option<String>,
}

fn tidied_outcome(
    read: &str,
    clipboard: Option<&str>,
    by: &str,
    tidied: Result<Tidied, AiError>,
) -> TidyOutcome {
    let read_nothing = read.trim().is_empty();
    let kept = |message: String| TidyOutcome {
        item: QuickItem::read_text(
            read.to_owned(),
            Some(TextTidy::Failed {
                by: by.to_owned(),
                message,
            }),
        ),
        copy: None,
    };
    match tidied {
        Err(err) if read_nothing => TidyOutcome {
            item: QuickItem::Notice {
                title: "Could not read the text".into(),
                message: err.to_string(),
            },
            copy: None,
        },
        Err(err) => kept(err.to_string()),
        Ok(tidied) if tidied.text.trim().is_empty() => {
            if read_nothing {
                TidyOutcome {
                    item: no_text_found(),
                    copy: None,
                }
            } else {
                kept("it found no text in the image".into())
            }
        }
        Ok(tidied) => {
            let changed = tidied.text != read.trim();
            let ours = read_nothing || clipboard == Some(read);
            let copy = (changed && ours).then(|| tidied.text.clone());
            TidyOutcome {
                item: QuickItem::Text {
                    misses_letters: ocr::misses_letters(&tidied.text),
                    original: (changed && !read_nothing).then(|| read.to_owned()),
                    tidy: Some(TextTidy::Done {
                        by: by.to_owned(),
                        format: tidied.format,
                        language: tidied.language,
                        changed,
                        copied: ours,
                    }),
                    text: tidied.text,
                },
                copy,
            }
        }
    }
}

pub fn finish_colour(app: &AppHandle, rgb: [u8; 3]) {
    match file_clipboard::copy_text(app, &quick::hex_colour(rgb)) {
        Ok(()) => {
            quick::show(app, QuickItem::colour(rgb));
        }
        Err(err) => report_failure(app, &format!("could not copy the colour: {err}")),
    }
}

pub fn report_failure(app: &AppHandle, message: &str) {
    eprintln!("Grab-it: capture failed: {message}");
    let _ = app.emit(CAPTURE_FAILED_EVENT, message);
    if cfg!(test) {
        return;
    }
    let app = app.clone();
    let message = message.to_owned();
    std::thread::spawn(move || quick::show(&app, QuickItem::Error { message }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_start_but_the_chooser_toggle_first_closes_a_held_tick() {
        for action in [
            Action::Screen,
            Action::Monitor(0),
            Action::Repeat,
            Action::Region,
            Action::Window,
            Action::Text,
            Action::Colour,
            Action::Record,
            Action::Scroll,
            Action::Steps,
            Action::AllInOne,
        ] {
            assert!(releases_tick_hold(action, false), "{action:?}");
        }
        assert!(!releases_tick_hold(Action::AllInOne, true));
    }

    #[test]
    fn actions_know_their_capture_mode() {
        assert_eq!(Action::Region.mode(), CaptureMode::Region);
        assert_eq!(Action::Window.mode(), CaptureMode::Window);
        assert_eq!(Action::Screen.mode(), CaptureMode::Screen);
        assert_eq!(Action::Monitor(1).mode(), CaptureMode::Monitor);
        assert_eq!(Action::Repeat.mode(), CaptureMode::Region);
    }

    #[test]
    fn text_and_colour_use_the_region_overlay_with_their_own_intent() {
        assert_eq!(Action::Text.mode(), CaptureMode::Region);
        assert_eq!(Action::Colour.mode(), CaptureMode::Region);
        assert_eq!(Action::Text.intent(), Intent::Text);
        assert_eq!(Action::Colour.intent(), Intent::Colour);
        assert_eq!(Action::Record.mode(), CaptureMode::Region);
        assert_eq!(Action::Record.intent(), Intent::Record);
        assert_eq!(Action::Region.intent(), Intent::Capture);
        assert_eq!(Action::Window.intent(), Intent::Capture);
    }

    #[test]
    fn record_and_all_in_one_stop_a_recording_under_way() {
        assert!(Action::Record.stops_recording());
        assert!(Action::AllInOne.stops_recording());
        for action in [
            Action::Region,
            Action::Window,
            Action::Screen,
            Action::Monitor(0),
            Action::Repeat,
            Action::Text,
            Action::Colour,
            Action::Steps,
        ] {
            assert!(!action.stops_recording(), "{action:?} must not stop it");
        }
    }

    #[test]
    fn all_in_one_starts_as_a_region_capture() {
        assert_eq!(Action::AllInOne.mode(), CaptureMode::Region);
        assert_eq!(Action::AllInOne.intent(), Intent::Capture);
    }

    fn save_in(
        folder: &std::path::Path,
        copy: bool,
        clipboard: Result<(), String>,
    ) -> (Result<(SavedCapture, bool), String>, Option<RgbaImage>) {
        let image = RgbaImage::from_pixel(3, 2, image::Rgba([9, 8, 7, 255]));
        let mut copied = None;
        let saved = save(
            &SaveDestination::flat(folder),
            Capture {
                image: &image,
                mode: CaptureMode::Region,
                foreground: &Foreground::default(),
                scale_factor: None,
                pointer: None,
            },
            copy,
            false,
            |_, _, _| {},
            |image, _| {
                copied = Some(image.clone());
                clipboard
            },
        );
        (saved, copied)
    }

    #[test]
    fn a_capture_that_cannot_be_saved_goes_to_the_clipboard() {
        let dir = tempfile::tempdir().unwrap();
        let blocked = dir.path().join("unplugged");
        std::fs::write(&blocked, b"not a folder").unwrap();
        for copy in [true, false] {
            let (saved, copied) = save_in(&blocked, copy, Ok(()));
            assert!(saved.unwrap_err().contains("only on your clipboard"));
            assert_eq!(copied.map(|image| image.dimensions()), Some((3, 2)));
        }
        let (saved, _) = save_in(&blocked, true, Err("could not copy it".into()));
        let message = saved.unwrap_err();
        assert!(message.contains("could not be saved ("), "{message}");
        assert!(message.contains("could not copy it"), "{message}");
    }

    #[test]
    fn a_saved_capture_is_copied_only_when_asked() {
        let dir = tempfile::tempdir().unwrap();
        let (saved, copied) = save_in(dir.path(), false, Ok(()));
        assert!(!saved.unwrap().1);
        assert!(copied.is_none());
        let (saved, copied) = save_in(dir.path(), true, Ok(()));
        assert!(saved.unwrap().1);
        assert!(copied.is_some());
        let (saved, _) = save_in(dir.path(), true, Err("busy".into()));
        assert!(!saved.unwrap().1);
    }

    fn tidied(text: &str, format: &str) -> Result<Tidied, AiError> {
        Ok(Tidied {
            text: text.into(),
            format: format.into(),
            language: None,
        })
    }

    #[test]
    fn tidied_text_replaces_what_ocr_copied() {
        let outcome = tidied_outcome(
            "{a: 1}",
            Some("{a: 1}"),
            "Claude Code",
            tidied("{\n  \"a\": 1\n}", "json"),
        );
        assert_eq!(outcome.copy.as_deref(), Some("{\n  \"a\": 1\n}"));
        assert_eq!(
            outcome.item,
            QuickItem::Text {
                text: "{\n  \"a\": 1\n}".into(),
                original: Some("{a: 1}".into()),
                misses_letters: false,
                tidy: Some(TextTidy::Done {
                    by: "Claude Code".into(),
                    format: "json".into(),
                    language: None,
                    changed: true,
                    copied: true,
                }),
            }
        );
    }

    #[test]
    fn something_copied_meanwhile_stays_on_the_clipboard() {
        let outcome = tidied_outcome("helo", Some("other"), "Codex", tidied("hello", "plain"));
        assert_eq!(outcome.copy, None);
        let QuickItem::Text {
            text,
            original,
            tidy: Some(TextTidy::Done { copied, .. }),
            ..
        } = outcome.item
        else {
            panic!("{:?}", outcome.item);
        };
        assert_eq!(text, "hello");
        assert_eq!(original.as_deref(), Some("helo"));
        assert!(!copied);
    }

    #[test]
    fn unchanged_text_copies_nothing_again() {
        let outcome = tidied_outcome("same\n", Some("same\n"), "Codex", tidied("same", "plain"));
        assert_eq!(outcome.copy, None);
        assert!(matches!(
            outcome.item,
            QuickItem::Text {
                original: None,
                tidy: Some(TextTidy::Done {
                    changed: false,
                    copied: true,
                    ..
                }),
                ..
            }
        ));
    }

    #[test]
    fn when_ocr_read_nothing_the_ai_text_is_copied() {
        let outcome = tidied_outcome("", Some("older"), "Claude Code", tidied("found", "plain"));
        assert_eq!(outcome.copy.as_deref(), Some("found"));
        assert!(matches!(
            outcome.item,
            QuickItem::Text { original: None, .. }
        ));
        let nothing = tidied_outcome(" ", None, "Claude Code", tidied("", "plain"));
        assert_eq!(nothing.item, no_text_found());
        assert_eq!(nothing.copy, None);
    }

    #[test]
    fn a_failure_keeps_what_ocr_read() {
        let failed = Err(AiError::Endpoint(
            "Claude Code failed: not signed in".into(),
        ));
        let outcome = tidied_outcome("text", Some("text"), "Claude Code", failed.clone());
        assert_eq!(outcome.copy, None);
        assert_eq!(
            outcome.item,
            QuickItem::Text {
                text: "text".into(),
                original: None,
                misses_letters: false,
                tidy: Some(TextTidy::Failed {
                    by: "Claude Code".into(),
                    message: "Claude Code failed: not signed in".into(),
                }),
            }
        );
        let nothing = tidied_outcome("", None, "Claude Code", failed);
        assert!(matches!(
            nothing.item,
            QuickItem::Notice { title, .. } if title == "Could not read the text"
        ));
        let empty = tidied_outcome("text", Some("text"), "Codex", tidied(" ", "plain"));
        assert!(matches!(
            empty.item,
            QuickItem::Text {
                tidy: Some(TextTidy::Failed { .. }),
                ..
            }
        ));
    }

    #[test]
    fn one_code_copies_its_value() {
        let outcome = code_outcome(vec![Code::new("QR code", "https://example.com")], "");
        assert_eq!(outcome.copy, "https://example.com");
        assert_eq!(
            outcome.item,
            QuickItem::Code {
                codes: vec![Code {
                    format: "QR code".into(),
                    value: "https://example.com".into(),
                    is_link: true,
                }],
                text: String::new(),
            }
        );
    }

    #[test]
    fn several_codes_copy_one_value_per_line() {
        let codes = vec![
            Code::new("QR code", "first"),
            Code::new("Code 128", "second"),
            Code::new("EAN-13", "4006381333931"),
        ];
        let outcome = code_outcome(codes.clone(), "  \n");
        assert_eq!(outcome.copy, "first\nsecond\n4006381333931");
        assert_eq!(
            outcome.item,
            QuickItem::Code {
                codes,
                text: String::new(),
            }
        );
    }

    #[test]
    fn text_around_a_code_is_kept_for_the_card_but_not_copied() {
        let outcome = code_outcome(
            vec![Code::new("QR code", "https://example.com/menu")],
            "Scan for the menu\n",
        );
        assert_eq!(outcome.copy, "https://example.com/menu");
        let QuickItem::Code { codes, text } = outcome.item else {
            panic!("{:?}", outcome.item);
        };
        assert_eq!(text, "Scan for the menu\n");
        assert_eq!(codes.len(), 1);
        assert!(codes[0].is_link);
    }

    #[test]
    fn scrolling_capture_opens_the_chooser_with_scroll_picked() {
        for region_toolbar in [false, true] {
            assert!(Action::Scroll.chooser(region_toolbar));
            assert!(Action::AllInOne.chooser(region_toolbar));
            assert_eq!(
                Action::Scroll.choice(region_toolbar),
                Some(overlay::Choice {
                    intent: Some(Intent::Scroll),
                    mode: None,
                    delay_seconds: None,
                    scroll_by_hand: None,
                })
            );
            assert_eq!(Action::AllInOne.choice(region_toolbar), None);
        }
        assert_eq!(Action::Scroll.mode(), CaptureMode::Region);
        assert!(!Action::Scroll.stops_recording());
    }

    #[test]
    fn region_opens_the_toolbar_on_capture_region_only_when_set() {
        assert!(!Action::Region.chooser(false));
        assert_eq!(Action::Region.choice(false), None);
        assert!(Action::Region.chooser(true));
        assert_eq!(
            Action::Region.choice(true),
            Some(overlay::Choice {
                intent: Some(Intent::Capture),
                mode: Some(CaptureMode::Region),
                delay_seconds: None,
                scroll_by_hand: None,
            })
        );
        for action in [Action::Window, Action::Screen, Action::Text, Action::Record] {
            assert!(!action.chooser(true));
            assert_eq!(action.choice(true), None);
        }
    }
}
