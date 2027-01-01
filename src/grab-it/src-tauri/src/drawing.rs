use std::{
    collections::HashMap,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Sender},
    },
    time::Duration,
};

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

use crate::rt::{AppHandle, WebviewWindow};
use crate::{ai::Drawn, windows::E2eBrowserArgs};

pub const LABEL_PREFIX: &str = "drawing-";
const PATIENCE: Duration = Duration::from_secs(60);

type Picture = Result<Vec<u8>, String>;

#[derive(Default)]
pub struct DrawingState(Mutex<HashMap<String, Sender<Picture>>>);

impl DrawingState {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, Sender<Picture>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self, label: &str, picture: Picture) {
        if let Some(sender) = self.lock().remove(label) {
            let _ = sender.send(picture);
        }
    }
}

fn picture(app: &AppHandle, id: i64, patience: Duration) -> Picture {
    static NEXT: AtomicU32 = AtomicU32::new(1);

    let label = format!("{LABEL_PREFIX}{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let (sender, receiver) = mpsc::channel();
    let state = app.state::<DrawingState>();
    state.lock().insert(label.clone(), sender);
    let url = format!("index.html#/drawing?{id}");
    let window = WebviewWindowBuilder::new(app, &label, WebviewUrl::App(url.into()))
        .e2e_browser_args()
        .title("Grab-it")
        .inner_size(200.0, 200.0)
        .skip_taskbar(true)
        .focused(false)
        .visible(false)
        .build();
    let drawn = match &window {
        Ok(_) => receiver
            .recv_timeout(patience)
            .unwrap_or_else(|_| Err("it took too long".into())),
        Err(err) => Err(err.to_string()),
    };
    state.lock().remove(&label);
    if let Ok(window) = window
        && let Err(err) = window.destroy()
    {
        eprintln!("Grab-it: could not close the window a capture was drawn in: {err}");
    }
    drawn
}

pub fn draw(app: &AppHandle, id: i64) -> Result<Drawn, String> {
    let png = picture(app, id, PATIENCE)?;
    let image = image::load_from_memory(&png).map_err(|err| err.to_string())?;
    let text = crate::ocr::read_now(app, &image.to_rgba8())
        .inspect_err(|err| eprintln!("Grab-it: an edited capture goes without its text: {err}"))
        .ok()
        .map(|lines| {
            lines
                .into_iter()
                .map(|line| line.text)
                .collect::<Vec<_>>()
                .join("\n")
        });
    Ok(Drawn { image, text })
}

#[tauri::command(async)]
pub fn drawing_done(
    request: tauri::ipc::Request<'_>,
    window: WebviewWindow,
    app: AppHandle,
) -> Result<(), String> {
    let tauri::ipc::InvokeBody::Raw(png) = request.body() else {
        return Err("expected image bytes".to_owned());
    };
    app.state::<DrawingState>()
        .finish(window.label(), Ok(png.clone()));
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn drawing_failed(message: String, window: WebviewWindow, app: AppHandle) {
    app.state::<DrawingState>()
        .finish(window.label(), Err(message));
}

#[cfg(test)]
pub(crate) fn expect_test_picture(app: &AppHandle, label: &str) -> mpsc::Receiver<Picture> {
    let (sender, receiver) = mpsc::channel();
    app.state::<DrawingState>()
        .lock()
        .insert(label.to_owned(), sender);
    receiver
}

#[cfg(test)]
pub(crate) fn test_picture(app: &AppHandle, id: i64) -> Picture {
    picture(app, id, Duration::from_millis(50))
}
