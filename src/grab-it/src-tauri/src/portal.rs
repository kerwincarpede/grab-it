use std::{
    fs,
    os::fd::AsFd,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use ashpd::desktop::{
    global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut},
    open_uri::OpenFileRequest,
    screenshot::Screenshot,
};
use futures_util::StreamExt;
use gtk::{glib, prelude::*};
use image::RgbaImage;

use crate::{
    actions::Action,
    capture::CaptureMode,
    hotkeys::{HotkeyAction, Hotkeys},
    rt::AppHandle,
};

const ASKING: &str =
    "Grab-it needs your permission to capture the screen.\nYour desktop asks for it once.";
const REFUSED: &str = "Your desktop did not let Grab-it capture the screen. If it asked for permission before, allow it in the desktop's settings, under the permissions of Grab-it.";
const REFUSED_BY_GNOME: &str = "GNOME does not let Grab-it capture the screen. Turn on Screenshots in GNOME's Settings, under Apps → Grab-it, then capture again.";
const ASK_MARGIN: i32 = 32;
const FOCUS_PATIENCE: Duration = Duration::from_secs(2);
const WINDOW_FADE: Duration = Duration::from_millis(500);

pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

pub async fn screenshot(app: &AppHandle, mode: CaptureMode) -> Result<Option<RgbaImage>, String> {
    let interactive = !matches!(mode, CaptureMode::Screen);
    let taken = match request_screenshot(interactive).await {
        Err(err) if !interactive && is_refused(&err) => ask_to_capture(app).await?,
        taken => taken,
    };
    match taken {
        Ok(response) => read_screenshot(&response).map(Some),
        Err(err) if is_cancelled(&err) => Ok(None),
        Err(err) => Err(format!("the screenshot portal failed: {err}")),
    }
}

async fn request_screenshot(interactive: bool) -> ashpd::Result<Screenshot> {
    Screenshot::request()
        .interactive(interactive)
        .modal(true)
        .send()
        .await
        .and_then(|request| request.response())
}

fn read_screenshot(response: &Screenshot) -> Result<RgbaImage, String> {
    let path = response
        .uri()
        .to_file_path()
        .map_err(|()| format!("the portal returned {}, not a file", response.uri()))?;
    let image = crate::picture::open(&path)
        .map_err(|err| format!("could not read the portal's screenshot: {err}"))?
        .to_rgba8();
    remove_portal_copy(&path);
    Ok(image)
}

fn remove_portal_copy(path: &Path) {
    if let Err(err) = fs::remove_file(path) {
        eprintln!(
            "Grab-it: could not remove the portal's copy {}: {err}",
            path.display()
        );
    }
}

async fn ask_to_capture(app: &AppHandle) -> Result<ashpd::Result<Screenshot>, String> {
    static ASKED: AtomicBool = AtomicBool::new(false);

    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !is_gnome(&desktop) {
        return Err(REFUSED.to_owned());
    }
    if ASKED.swap(true, Ordering::Relaxed) {
        return Err(REFUSED_BY_GNOME.to_owned());
    }
    let window = AskWindow::open(app).await?;
    let asked = request_screenshot(false).await;
    let was_in_front = window.was_in_front;
    window.close().await;
    match asked {
        Ok(with_window) => {
            if let Ok(path) = with_window.uri().to_file_path() {
                remove_portal_copy(&path);
            }
            Ok(request_screenshot(false).await)
        }
        Err(err) if is_refused(&err) || is_cancelled(&err) => {
            ASKED.store(was_in_front, Ordering::Relaxed);
            Err(REFUSED_BY_GNOME.to_owned())
        }
        Err(err) => Ok(Err(err)),
    }
}

fn is_gnome(desktop: &str) -> bool {
    desktop
        .split(':')
        .any(|name| name.eq_ignore_ascii_case("GNOME"))
}

struct AskWindow {
    app: AppHandle,
    window: glib::SendWeakRef<gtk::Window>,
    was_in_front: bool,
}

impl AskWindow {
    async fn open(app: &AppHandle) -> Result<Self, String> {
        let fail = || "could not open a window to ask for permission".to_owned();
        let (opened, mut windows) = tauri::async_runtime::channel(1);
        let (answered, mut in_front) = tauri::async_runtime::channel(1);
        app.run_on_main_thread(move || {
            let window = gtk::Window::new(gtk::WindowType::Toplevel);
            window.set_title("Grab-it");
            window.set_resizable(false);
            window.set_position(gtk::WindowPosition::Center);
            let text = gtk::Label::new(Some(ASKING));
            text.set_margin(ASK_MARGIN);
            window.add(&text);
            let gave_up = answered.clone();
            glib::timeout_add_local_once(FOCUS_PATIENCE, move || {
                let _ = gave_up.try_send(false);
            });
            window.connect_is_active_notify(move |window| {
                if window.is_active() {
                    let _ = answered.try_send(true);
                }
            });
            window.show_all();
            window.present();
            let _ = opened.try_send(glib::SendWeakRef::from(window.downgrade()));
        })
        .map_err(|_| fail())?;
        Ok(Self {
            app: app.clone(),
            window: windows.recv().await.ok_or_else(fail)?,
            was_in_front: in_front.recv().await.unwrap_or(false),
        })
    }

    async fn close(self) {
        let window = self.window;
        let (gone, mut wait) = tauri::async_runtime::channel::<()>(1);
        let closing = self.app.run_on_main_thread(move || {
            if let Some(window) = window.upgrade() {
                unsafe { window.destroy() };
            }
            glib::timeout_add_local_once(WINDOW_FADE, move || drop(gone));
        });
        if closing.is_ok() {
            wait.recv().await;
        }
    }
}

pub async fn pick_colour() -> Result<Option<[u8; 3]>, String> {
    let picked = ashpd::desktop::Color::pick()
        .send()
        .await
        .and_then(|request| request.response());
    match picked {
        Ok(colour) => Ok(Some(
            [colour.red(), colour.green(), colour.blue()].map(channel_to_byte),
        )),
        Err(err) if is_cancelled(&err) => Ok(None),
        Err(err) => Err(format!("the colour picker portal failed: {err}")),
    }
}

pub async fn open_with(path: &Path) -> Result<(), String> {
    let file =
        fs::File::open(path).map_err(|err| format!("could not open {}: {err}", path.display()))?;
    let opened = OpenFileRequest::default()
        .ask(true)
        .send_file(&file.as_fd())
        .await
        .and_then(|request| request.response());
    match opened {
        Ok(()) => Ok(()),
        Err(err) if is_cancelled(&err) => Ok(()),
        Err(err) => Err(format!("could not ask which app to open it with: {err}")),
    }
}

fn is_refused(err: &ashpd::Error) -> bool {
    matches!(
        err,
        ashpd::Error::Response(ashpd::desktop::ResponseError::Other)
    )
}

fn is_cancelled(err: &ashpd::Error) -> bool {
    matches!(
        err,
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled)
    )
}

pub fn channel_to_byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

pub fn portal_trigger(accelerator: &str) -> String {
    accelerator
        .split('+')
        .map(|part| match part.trim().to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" | "COMMANDORCONTROL" | "CMDORCTRL" | "COMMANDORCTRL"
            | "CMDORCONTROL" => "CTRL".to_owned(),
            "ALT" | "OPTION" => "ALT".to_owned(),
            "SHIFT" => "SHIFT".to_owned(),
            "SUPER" | "CMD" | "COMMAND" | "META" => "LOGO".to_owned(),
            _ => keysym(part.trim()).map_or_else(|| part.trim().to_owned(), str::to_owned),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn keysym(key: &str) -> Option<&'static str> {
    use tauri_plugin_global_shortcut::{Code, Shortcut};
    Some(match key.parse::<Shortcut>().ok()?.key {
        Code::PrintScreen => "Print",
        Code::ScrollLock => "Scroll_Lock",
        Code::Comma => "comma",
        Code::Period => "period",
        Code::Slash => "slash",
        Code::Backslash => "backslash",
        Code::Semicolon => "semicolon",
        Code::Quote => "apostrophe",
        Code::BracketLeft => "bracketleft",
        Code::BracketRight => "bracketright",
        Code::Backquote => "grave",
        Code::Minus => "minus",
        Code::Equal => "equal",
        Code::Space => "space",
        Code::Enter => "Return",
        Code::Backspace => "BackSpace",
        Code::PageUp => "Page_Up",
        Code::PageDown => "Page_Down",
        Code::Numpad0 => "KP_0",
        Code::Numpad1 => "KP_1",
        Code::Numpad2 => "KP_2",
        Code::Numpad3 => "KP_3",
        Code::Numpad4 => "KP_4",
        Code::Numpad5 => "KP_5",
        Code::Numpad6 => "KP_6",
        Code::Numpad7 => "KP_7",
        Code::Numpad8 => "KP_8",
        Code::Numpad9 => "KP_9",
        _ => return None,
    })
}

pub async fn run_global_shortcuts(
    hotkeys: Hotkeys,
    on_activated: impl Fn(HotkeyAction) + Send + Sync,
    on_bound: impl Fn(Vec<(HotkeyAction, String)>) + Send + Sync,
) -> Result<(), String> {
    let fail = |err: ashpd::Error| format!("the GlobalShortcuts portal is not available: {err}");
    let portal = GlobalShortcuts::new().await.map_err(fail)?;
    let session = portal.create_session().await.map_err(fail)?;
    let shortcuts: Vec<NewShortcut> = hotkeys
        .entries()
        .iter()
        .filter_map(|(action, _, accelerator)| {
            let trigger = portal_trigger(accelerator);
            Some(
                NewShortcut::new(shortcut_id(*action)?, description(*action))
                    .preferred_trigger(Some(trigger.as_str())),
            )
        })
        .collect();
    let changed = portal.receive_shortcuts_changed().await.map_err(fail)?;
    let activated = portal.receive_activated().await.map_err(fail)?;
    let mut closed = session.receive_closed().await.map_err(fail)?;
    let bound = portal
        .bind_shortcuts(&session, &shortcuts, None)
        .await
        .and_then(|request| request.response())
        .map_err(fail)?;
    let labels = |shortcuts: &[Shortcut]| {
        shortcuts
            .iter()
            .filter_map(|shortcut| {
                Some((
                    action_for_id(shortcut.id())?,
                    shortcut.trigger_description().to_owned(),
                ))
            })
            .collect()
    };
    on_bound(labels(bound.shortcuts()));
    let updates = changed.map(|event| on_bound(labels(event.shortcuts())));
    let presses = activated.map(|event| {
        if let Some(action) = action_for_id(event.shortcut_id()) {
            on_activated(action);
        }
    });
    futures_util::stream::select(updates, presses)
        .take_until(closed.next())
        .for_each(|()| async {})
        .await;
    Ok(())
}

fn shortcut_id(action: HotkeyAction) -> Option<&'static str> {
    match action {
        HotkeyAction::Capture(Action::AllInOne) => Some("all-in-one"),
        HotkeyAction::Capture(Action::Region) => Some("capture-region"),
        HotkeyAction::Capture(Action::Window) => Some("capture-window"),
        HotkeyAction::Capture(Action::Screen) => Some("capture-screen"),
        HotkeyAction::Capture(Action::Text) => Some("capture-text"),
        HotkeyAction::Capture(Action::Colour) => Some("pick-colour"),
        HotkeyAction::Capture(Action::Steps) => Some("step-capture"),
        HotkeyAction::Capture(
            Action::Monitor(_) | Action::Repeat | Action::Record | Action::Scroll,
        ) => None,
        HotkeyAction::PauseRecording | HotkeyAction::StopRecording => None,
        HotkeyAction::Library => Some("open-library"),
    }
}

fn description(action: HotkeyAction) -> &'static str {
    match action {
        HotkeyAction::Capture(Action::AllInOne) => "Capture & record…",
        HotkeyAction::Capture(Action::Region | Action::Repeat) => "Capture a region",
        HotkeyAction::Capture(Action::Window) => "Capture a window",
        HotkeyAction::Capture(Action::Screen | Action::Monitor(_)) => "Capture the screen",
        HotkeyAction::Capture(Action::Text) => "Capture text",
        HotkeyAction::Capture(Action::Colour) => "Pick a colour",
        HotkeyAction::Capture(Action::Record) => "Record the screen",
        HotkeyAction::Capture(Action::Steps) => "Start or stop a step capture",
        HotkeyAction::Capture(Action::Scroll) => "Scrolling capture",
        HotkeyAction::PauseRecording => "Pause or resume a recording",
        HotkeyAction::StopRecording => "Stop a recording",
        HotkeyAction::Library => "Open the Grab-it library",
    }
}

fn action_for_id(id: &str) -> Option<HotkeyAction> {
    Hotkeys::default()
        .entries()
        .into_iter()
        .map(|(action, _, _)| action)
        .find(|action| shortcut_id(*action) == Some(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerators_become_portal_triggers() {
        assert_eq!(portal_trigger("PrintScreen"), "Print");
        assert_eq!(portal_trigger("Alt+PrintScreen"), "ALT+Print");
        assert_eq!(portal_trigger("Pause"), "Pause");
        assert_eq!(portal_trigger("Shift+ScrollLock"), "SHIFT+Scroll_Lock");
        assert_eq!(portal_trigger("Ctrl+Shift+S"), "CTRL+SHIFT+S");
        assert_eq!(portal_trigger("Super+2"), "LOGO+2");
        for (key, keysym) in [
            (",", "comma"),
            (".", "period"),
            ("/", "slash"),
            ("\\", "backslash"),
            (";", "semicolon"),
            ("'", "apostrophe"),
            ("[", "bracketleft"),
            ("]", "bracketright"),
            ("`", "grave"),
            ("-", "minus"),
            ("=", "equal"),
            ("Space", "space"),
            ("Enter", "Return"),
            ("Backspace", "BackSpace"),
            ("PageUp", "Page_Up"),
            ("PageDown", "Page_Down"),
            ("Numpad0", "KP_0"),
            ("Numpad9", "KP_9"),
            ("Tab", "Tab"),
            ("Delete", "Delete"),
            ("Insert", "Insert"),
            ("Home", "Home"),
            ("End", "End"),
            ("Up", "Up"),
            ("Left", "Left"),
            ("F12", "F12"),
        ] {
            assert_eq!(
                portal_trigger(&format!("Ctrl+{key}")),
                format!("CTRL+{keysym}")
            );
        }
    }

    #[test]
    fn gnome_is_known_by_any_of_the_desktops_names() {
        assert!(is_gnome("GNOME"));
        assert!(is_gnome("ubuntu:GNOME"));
        assert!(!is_gnome("KDE"));
        assert!(!is_gnome("GNOME-Flashback"));
        assert!(!is_gnome(""));
    }

    #[test]
    fn colour_channels_become_bytes() {
        assert_eq!(channel_to_byte(0.0), 0);
        assert_eq!(channel_to_byte(1.0), 255);
        assert_eq!(channel_to_byte(0.5), 128);
        assert_eq!(channel_to_byte(7.0), 255);
        assert_eq!(channel_to_byte(-1.0), 0);
    }

    #[test]
    fn shortcut_ids_round_trip() {
        for (action, _, _) in Hotkeys::default().entries() {
            if action.may_be_empty() {
                assert_eq!(shortcut_id(action), None);
                continue;
            }
            let id = shortcut_id(action).expect("every hotkey has an id");
            assert_eq!(action_for_id(id), Some(action));
        }
        assert_eq!(shortcut_id(HotkeyAction::Capture(Action::Monitor(0))), None);
        assert_eq!(action_for_id("other"), None);
    }
}
