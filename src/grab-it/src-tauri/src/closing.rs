use std::{
    collections::HashMap,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};

use tauri::{Emitter, EventTarget, Manager, State};

use crate::rt::{AppHandle, WebviewWindow};
use crate::steps;
use crate::windows::{EDITOR_LABEL_PREFIX, GUIDE_LABEL, MAIN_LABEL, RECORDING_LABEL_PREFIX};

pub const SAVE_EDITS_EVENT: &str = "save-edits";
pub const NOT_SAVED: &str =
    "Some edits could not be saved. Look at the open windows, then try again.";

const PATIENCE: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edits {
    Saved,
    Refused,
    Unanswered,
}

#[derive(Default)]
pub struct ClosingState {
    last_request: AtomicU32,
    waiting: Mutex<HashMap<u32, Sender<(String, bool)>>>,
}

impl ClosingState {
    fn waiting(&self) -> MutexGuard<'_, HashMap<u32, Sender<(String, bool)>>> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, request: u32, label: &str, saved: bool) {
        if let Some(asker) = self.waiting().get(&request) {
            let _ = asker.send((label.to_owned(), saved));
        }
    }
}

fn holds_edits(label: &str) -> bool {
    label == MAIN_LABEL
        || label == GUIDE_LABEL
        || label.starts_with(EDITOR_LABEL_PREFIX)
        || label.starts_with(RECORDING_LABEL_PREFIX)
}

fn windows_with_edits(app: &AppHandle) -> Vec<WebviewWindow> {
    app.webview_windows()
        .into_iter()
        .filter(|(label, _)| holds_edits(label))
        .map(|(_, window)| window)
        .collect()
}

#[cfg(any(target_os = "macos", test))]
pub fn has_windows(app: &AppHandle) -> bool {
    !windows_with_edits(app).is_empty()
}

pub fn save_windows(app: &AppHandle) -> Vec<WebviewWindow> {
    let windows = windows_with_edits(app);
    let answers = ask(app, &windows, PATIENCE);
    windows
        .into_iter()
        .zip(answers)
        .filter(|(_, edits)| *edits == Edits::Refused)
        .map(|(window, _)| window)
        .collect()
}

pub fn finish_windows(app: &AppHandle, trigger: steps::Trigger) -> Result<(), String> {
    let guide = steps::finish(app, trigger);
    let refused = save_windows(app);
    let Some(first) = refused.first() else {
        return Ok(());
    };
    if let Some(guide) = guide
        && refused.iter().all(|window| window.label() != GUIDE_LABEL)
        && let Err(err) = steps::show_guide(app, &guide)
    {
        eprintln!("Grab-it: could not open the guide: {err}");
    }
    Err(first.label().to_owned())
}

pub fn save_window(window: &WebviewWindow) -> Edits {
    ask(window.app_handle(), std::slice::from_ref(window), PATIENCE)[0]
}

fn ask(app: &AppHandle, windows: &[WebviewWindow], patience: Duration) -> Vec<Edits> {
    let state = app.state::<ClosingState>();
    let request = state.last_request.fetch_add(1, Ordering::Relaxed) + 1;
    let (answer, answers) = mpsc::channel();
    state.waiting().insert(request, answer);
    let mut edits: HashMap<String, Edits> = windows
        .iter()
        .map(|window| (window.label().to_owned(), Edits::Unanswered))
        .collect();
    for label in edits.keys() {
        if let Err(err) = app.emit_to(EventTarget::labeled(label), SAVE_EDITS_EVENT, request) {
            eprintln!("Grab-it: could not ask {label} to save its edits: {err}");
        }
    }
    let deadline = Instant::now() + patience;
    loop {
        for (label, edits) in &mut edits {
            if *edits == Edits::Unanswered && app.get_webview_window(label).is_none() {
                *edits = Edits::Saved;
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !edits.values().any(|edits| *edits == Edits::Unanswered) {
            break;
        }
        match answers.recv_timeout(left.min(CHECK_EVERY)) {
            Ok((label, saved)) => {
                if let Some(edits) = edits.get_mut(&label) {
                    *edits = if saved { Edits::Saved } else { Edits::Refused };
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    state.waiting().remove(&request);
    windows
        .iter()
        .map(|window| {
            let edits = edits[window.label()];
            if edits == Edits::Unanswered {
                eprintln!(
                    "Grab-it: gave up waiting for {} to save its edits",
                    window.label()
                );
            }
            edits
        })
        .collect()
}

#[tauri::command]
#[specta::specta]
pub fn edits_saved(
    request: u32,
    saved: bool,
    window: WebviewWindow,
    state: State<'_, ClosingState>,
) {
    state.answer(request, window.label(), saved);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::{
        App, Listener, WebviewUrl, WebviewWindowBuilder,
        test::{MockRuntime, mock_builder, mock_context, noop_assets},
    };

    const SOON: Duration = Duration::from_millis(300);

    fn app_with(labels: &[&str]) -> App<MockRuntime> {
        let app = mock_builder()
            .manage(ClosingState::default())
            .build(mock_context(noop_assets()))
            .unwrap();
        for label in labels {
            WebviewWindowBuilder::new(&app, *label, WebviewUrl::default())
                .build()
                .unwrap();
        }
        app
    }

    fn page_answers(app: &AppHandle, label: &'static str, saved: bool) {
        let handle = app.clone();
        app.get_webview_window(label)
            .unwrap()
            .listen(SAVE_EDITS_EVENT, move |event| {
                let request = event.payload().parse().unwrap();
                let handle = handle.clone();
                std::thread::spawn(move || {
                    handle.state::<ClosingState>().answer(request, label, saved);
                });
            });
    }

    #[test]
    fn every_window_that_can_hold_edits_is_asked_and_those_that_refuse_are_named() {
        let app = app_with(&[
            "main",
            "guide",
            "editor-1",
            "recording-2",
            "overlay-3",
            "quick",
        ]);
        let app = app.handle();
        for (label, saved) in [
            ("main", true),
            ("guide", false),
            ("editor-1", true),
            ("recording-2", true),
        ] {
            page_answers(app, label, saved);
        }
        let asked = Instant::now();
        let refused = save_windows(app);
        assert!(
            asked.elapsed() < PATIENCE,
            "the overlay and card are not waited for"
        );
        let refused: Vec<_> = refused.iter().map(|window| window.label()).collect();
        assert_eq!(refused, ["guide"]);
        assert!(has_windows(app));
        assert!(app.state::<ClosingState>().waiting().is_empty());
    }

    #[test]
    fn a_window_that_does_not_answer_is_given_up_on() {
        let app = app_with(&["editor-1", "editor-2"]);
        let app = app.handle();
        page_answers(app, "editor-1", true);
        let windows = ["editor-1", "editor-2"].map(|label| app.get_webview_window(label).unwrap());
        let asked = Instant::now();
        assert_eq!(ask(app, &windows, SOON), [Edits::Saved, Edits::Unanswered]);
        assert!(asked.elapsed() >= SOON);
    }

    #[test]
    fn nothing_is_waited_for_without_windows_that_hold_edits() {
        let app = app_with(&["quick"]);
        assert!(!has_windows(app.handle()));
        let asked = Instant::now();
        assert!(save_windows(app.handle()).is_empty());
        assert!(asked.elapsed() < SOON);
    }
}
