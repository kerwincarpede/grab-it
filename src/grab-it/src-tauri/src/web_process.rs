use std::{
    cell::Cell,
    time::{Duration, Instant},
};

use tauri::{Manager, plugin::TauriPlugin};
use webkit2gtk::WebViewExt;

use crate::{overlay, rt::Rt};

const AGAIN_SOON: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    EndCapture,
    Reload,
    Close,
}

fn answer(label: &str, since_last: Option<Duration>) -> Answer {
    if overlay::is_overlay(label) {
        Answer::EndCapture
    } else if since_last.is_some_and(|since| since < AGAIN_SOON) {
        Answer::Close
    } else {
        Answer::Reload
    }
}

pub fn outlived_by_windows() -> TauriPlugin<Rt> {
    tauri::plugin::Builder::new("web-process")
        .on_webview_ready(|webview| {
            let app = webview.app_handle().clone();
            let label = webview.label().to_owned();
            let watched = webview.with_webview(move |webview| {
                let last = Cell::new(None::<Instant>);
                webview
                    .inner()
                    .connect_web_process_terminated(move |view, reason| {
                        let since_last = last.replace(Some(Instant::now()));
                        let answer = answer(&label, since_last.map(|at| at.elapsed()));
                        eprintln!("Grab-it: the page of {label} ended ({reason:?}): {answer:?}");
                        match answer {
                            Answer::EndCapture => overlay::page_ended(&app, &label),
                            Answer::Reload => view.reload(),
                            Answer::Close => {
                                if let Some(window) = app.get_webview_window(&label) {
                                    let _ = window.destroy();
                                }
                            }
                        }
                    });
            });
            if let Err(err) = watched {
                eprintln!("Grab-it: a window may stay blank if its page ends: {err}");
            }
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_loads_again_once_and_closes_when_its_page_keeps_ending() {
        for label in ["main", "editor-1", "recording-1", "guide", "pin-2", "quick"] {
            assert_eq!(answer(label, None), Answer::Reload);
            assert_eq!(answer(label, Some(AGAIN_SOON)), Answer::Reload);
            assert_eq!(answer(label, Some(Duration::from_secs(1))), Answer::Close);
        }
    }

    #[test]
    fn an_overlay_is_never_used_again() {
        assert_eq!(answer("overlay-3", None), Answer::EndCapture);
    }
}
