use std::{
    collections::HashMap,
    fs,
    os::fd::AsFd,
    path::Path,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};

use ashpd::{
    desktop::{
        Session,
        global_shortcuts::{GlobalShortcuts, NewShortcut},
        open_uri::OpenFileRequest,
        screenshot::Screenshot,
    },
    zbus::{
        self,
        zvariant::{OwnedObjectPath, OwnedValue, Value},
    },
};
use futures_util::StreamExt;
use gtk::{glib, prelude::*};
use image::RgbaImage;

use crate::{
    actions::Action,
    capture::{CaptureMode, Rect, crop},
    desktop_keys::Answer,
    hotkeys::{HotkeyAction, Hotkeys},
    rt::{AppHandle, WebviewWindow},
    screen::MonitorInfo,
};

const ASKING: &str =
    "Grab-it needs your permission to capture the screen.\nYour desktop asks for it once.";
const REFUSED: &str = "Grab-it is missing the permission to capture the screen. Allow it in your desktop's settings, under the permissions of Grab-it, then capture again.";
const REFUSED_BY_GNOME: &str = "Grab-it is missing the permission to capture the screen. Turn on Screenshots in GNOME's Settings, under Apps → Grab-it, then capture again.";
const REFUSED_BY_KDE: &str = "Grab-it is missing the permission to capture the screen. Set Take screenshots to Allow in System Settings, under Security & Privacy → Application Permissions → Grab-it, then capture again.";
const QUICKEST_CANCEL: Duration = Duration::from_millis(250);
const LAYOUT_TOLERANCE: f64 = 0.01;
const ASK_MARGIN: i32 = 32;
const FOCUS_PATIENCE: Duration = Duration::from_secs(2);
const WINDOW_FADE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desktop {
    Gnome,
    Kde,
    Other,
}

impl Desktop {
    pub fn current() -> Self {
        Self::named(&std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
    }

    fn named(names: &str) -> Self {
        let has = |wanted: &str| {
            names
                .split(':')
                .any(|name| name.eq_ignore_ascii_case(wanted))
        };
        if has("GNOME") {
            Self::Gnome
        } else if has("KDE") {
            Self::Kde
        } else {
            Self::Other
        }
    }

    fn picker_lacks(self, action: Action) -> bool {
        self == Self::Kde
            && matches!(
                action,
                Action::Region | Action::Window | Action::Text | Action::AllInOne
            )
    }

    fn refusal(self) -> &'static str {
        match self {
            Self::Gnome => REFUSED_BY_GNOME,
            Self::Kde => REFUSED_BY_KDE,
            Self::Other => REFUSED,
        }
    }
}

pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

pub async fn screenshot(app: &AppHandle, mode: CaptureMode) -> Result<Option<RgbaImage>, String> {
    let interactive = !matches!(mode, CaptureMode::Screen);
    let asked = Instant::now();
    let taken = match request_screenshot(interactive).await {
        Err(err) if !interactive && is_refused(&err) => ask_to_capture(app).await?,
        taken => taken,
    };
    match taken {
        Ok(response) => read_screenshot(&response).map(Some),
        Err(err) if is_cancelled(&err) => Ok(None),
        Err(err) if interactive && was_closed(Desktop::current(), &err, asked.elapsed()) => {
            Ok(None)
        }
        Err(err) => Err(format!("the screenshot portal failed: {err}")),
    }
}

pub fn crops_itself(action: Action) -> bool {
    Desktop::current().picker_lacks(action)
}

pub fn capture_monitors(app: &AppHandle) -> Result<Vec<(MonitorInfo, RgbaImage)>, String> {
    let image = tauri::async_runtime::block_on(screenshot(app, CaptureMode::Screen))?
        .ok_or_else(|| Desktop::current().refusal().to_owned())?;
    let monitors = app
        .available_monitors()
        .map_err(|err| format!("could not list the monitors: {err}"))?;
    let places: Vec<Rect> = monitors
        .iter()
        .map(|monitor| {
            let position = monitor.position().to_logical(monitor.scale_factor());
            let size = monitor.size().to_logical(monitor.scale_factor());
            Rect {
                x: position.x,
                y: position.y,
                width: size.width,
                height: size.height,
            }
        })
        .collect();
    split_monitors(&image, &places)
        .ok_or_else(|| "the desktop's picture does not fit the monitors".to_owned())
}

fn split_monitors(image: &RgbaImage, places: &[Rect]) -> Option<Vec<(MonitorInfo, RgbaImage)>> {
    let mut places = places.to_vec();
    places.sort_by_key(|place| (place.x, place.y));
    places.dedup();
    let left = places.iter().map(|place| place.x).min()?;
    let top = places.iter().map(|place| place.y).min()?;
    let right = places.iter().map(|p| p.x + p.width as i32).max()?;
    let bottom = places.iter().map(|p| p.y + p.height as i32).max()?;
    let across = f64::from(image.width()) / f64::from(right - left);
    let down = f64::from(image.height()) / f64::from(bottom - top);
    if !(across > 0.0 && (across - down).abs() < across * LAYOUT_TOLERANCE) {
        return None;
    }
    places
        .into_iter()
        .enumerate()
        .map(|(index, place)| {
            let edge = |at: i32, scale: f64| (f64::from(at) * scale).round() as i32;
            let (x, y) = (edge(place.x - left, across), edge(place.y - top, down));
            let pixels = Rect {
                x,
                y,
                width: (edge(place.x - left + place.width as i32, across) - x) as u32,
                height: (edge(place.y - top + place.height as i32, down) - y) as u32,
            };
            let monitor = MonitorInfo {
                index,
                name: String::new(),
                x: place.x,
                y: place.y,
                width: place.width,
                height: place.height,
                scale_factor: across,
                is_primary: index == 0,
            };
            Some((monitor, crop(image, pixels)?))
        })
        .collect()
}

pub fn cover_monitor_at(
    window: &WebviewWindow,
    position: tauri::LogicalPosition<i32>,
) -> tauri::Result<()> {
    if !is_wayland() {
        return Ok(());
    }
    let target = window.clone();
    window.run_on_main_thread(move || {
        let Ok(window) = target.gtk_window() else {
            return;
        };
        let (display, Some(screen)) = (window.display(), GtkWindowExt::screen(&window)) else {
            return;
        };
        let monitor = (0..display.n_monitors()).find(|index| {
            display.monitor(*index).is_some_and(|monitor| {
                let place = monitor.geometry();
                (place.x(), place.y()) == (position.x, position.y)
            })
        });
        if let Some(monitor) = monitor {
            window.fullscreen_on_monitor(&screen, monitor);
        }
    })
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

    let desktop = Desktop::current();
    if desktop != Desktop::Gnome || ASKED.swap(true, Ordering::Relaxed) {
        return Err(desktop.refusal().to_owned());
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
            Err(desktop.refusal().to_owned())
        }
        Err(err) => Ok(Err(err)),
    }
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
    let asked = Instant::now();
    let picked = ashpd::desktop::Color::pick()
        .send()
        .await
        .and_then(|request| request.response());
    match picked {
        Ok(colour) => Ok(Some(
            [colour.red(), colour.green(), colour.blue()].map(channel_to_byte),
        )),
        Err(err) if was_closed(Desktop::current(), &err, asked.elapsed()) => Ok(None),
        Err(err) => Err(format!("the colour picker portal failed: {err}")),
    }
}

pub async fn open_with(path: &Path) -> Result<(), String> {
    let file =
        fs::File::open(path).map_err(|err| format!("could not open {}: {err}", path.display()))?;
    let asked = Instant::now();
    let opened = OpenFileRequest::default()
        .ask(true)
        .send_file(&file.as_fd())
        .await
        .and_then(|request| request.response());
    match opened {
        Ok(()) => Ok(()),
        Err(err) if was_closed(Desktop::current(), &err, asked.elapsed()) => Ok(()),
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

fn was_closed(desktop: Desktop, err: &ashpd::Error, open_for: Duration) -> bool {
    is_cancelled(err) || (is_refused(err) && desktop != Desktop::Kde && open_for >= QUICKEST_CANCEL)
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

type Described = Vec<(String, HashMap<String, OwnedValue>)>;

fn labels(shortcuts: Described) -> Vec<(HotkeyAction, String)> {
    shortcuts
        .into_iter()
        .filter_map(|(id, described)| {
            let label = described
                .get("trigger_description")
                .and_then(|label| label.downcast_ref::<String>().ok())
                .unwrap_or_default();
            Some((action_for_id(&id)?, label))
        })
        .collect()
}

async fn bind(
    portal: &GlobalShortcuts<'_>,
    session: &Session<'_, GlobalShortcuts<'_>>,
    shortcuts: &[NewShortcut],
) -> zbus::Result<Answer> {
    static ASKED: AtomicU64 = AtomicU64::new(1);

    let token = format!("grab_it_{}", ASKED.fetch_add(1, Ordering::Relaxed));
    let connection = portal.connection();
    let sender = connection
        .unique_name()
        .map(|name| name.trim_start_matches(':').replace('.', "_"))
        .unwrap_or_default();
    let request = zbus::Proxy::new(
        connection,
        portal.destination().to_owned(),
        format!("/org/freedesktop/portal/desktop/request/{sender}/{token}"),
        "org.freedesktop.portal.Request",
    )
    .await?;
    let mut responses = request.receive_signal("Response").await?;
    let options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
    portal
        .call_method("BindShortcuts", &(session, shortcuts, "", options))
        .await?;
    let response = responses.next().await.ok_or(zbus::Error::InvalidReply)?;
    let (code, mut results): (u32, HashMap<String, OwnedValue>) = response.body().deserialize()?;
    if code != 0 {
        return Ok(Answer::Declined);
    }
    let shortcuts = match results.remove("shortcuts") {
        Some(shortcuts) => Described::try_from(shortcuts)?,
        None => Described::new(),
    };
    Ok(Answer::Bound(labels(shortcuts)))
}

pub async fn run_global_shortcuts(
    hotkeys: Hotkeys,
    on_activated: impl Fn(HotkeyAction) + Send + Sync,
    on_bound: impl Fn(Answer) + Send + Sync,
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
    let changed = portal
        .receive_signal("ShortcutsChanged")
        .await
        .map_err(|err| fail(err.into()))?;
    let activated = portal.receive_activated().await.map_err(fail)?;
    let mut closed = session.receive_closed().await.map_err(fail)?;
    on_bound(
        bind(&portal, &session, &shortcuts)
            .await
            .map_err(|err| fail(err.into()))?,
    );
    let updates = changed.map(|event| {
        if let Ok((_, shortcuts)) = event.body().deserialize::<(OwnedObjectPath, Described)>() {
            on_bound(Answer::Bound(labels(shortcuts)));
        }
    });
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

pub fn offered_to_desktop(action: HotkeyAction) -> bool {
    shortcut_id(action).is_some()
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
    fn the_desktop_is_known_by_any_of_its_names() {
        assert_eq!(Desktop::named("GNOME"), Desktop::Gnome);
        assert_eq!(Desktop::named("ubuntu:GNOME"), Desktop::Gnome);
        assert_eq!(Desktop::named("KDE"), Desktop::Kde);
        for other in ["GNOME-Flashback", "sway", ""] {
            assert_eq!(Desktop::named(other), Desktop::Other, "{other}");
        }
    }

    #[test]
    fn grab_it_picks_the_area_where_the_desktops_picker_cannot() {
        for action in [
            Action::Region,
            Action::Window,
            Action::Text,
            Action::AllInOne,
        ] {
            assert!(Desktop::Kde.picker_lacks(action), "{action:?}");
            assert!(!Desktop::Gnome.picker_lacks(action), "{action:?}");
            assert!(!Desktop::Other.picker_lacks(action), "{action:?}");
        }
        for action in [
            Action::Screen,
            Action::Monitor(0),
            Action::Colour,
            Action::Repeat,
            Action::Record,
        ] {
            assert!(!Desktop::Kde.picker_lacks(action), "{action:?}");
        }
    }

    fn place(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn one_picture_of_every_monitor_is_cut_at_their_edges() {
        let image = RgbaImage::from_fn(600, 400, |x, _| {
            image::Rgba(if x < 400 {
                [1, 0, 0, 255]
            } else {
                [2, 0, 0, 255]
            })
        });
        let places = [place(100, -50, 100, 100), place(-100, -50, 200, 200)];
        let split = split_monitors(&image, &places).unwrap();
        let sizes: Vec<_> = split
            .iter()
            .map(|(monitor, image)| {
                (
                    (monitor.x, monitor.y),
                    monitor.scale_factor,
                    image.dimensions(),
                    image.get_pixel(0, 0).0[0],
                )
            })
            .collect();
        assert_eq!(
            sizes,
            [
                ((-100, -50), 2.0, (400, 400), 1),
                ((100, -50), 2.0, (200, 200), 2)
            ]
        );
    }

    #[test]
    fn a_picture_that_does_not_fit_the_monitors_is_refused() {
        let image = RgbaImage::new(300, 100);
        assert!(split_monitors(&image, &[place(0, 0, 100, 100)]).is_none());
        assert!(split_monitors(&image, &[]).is_none());
    }

    #[test]
    fn mirrored_monitors_are_covered_once() {
        let image = RgbaImage::new(125, 125);
        let split =
            split_monitors(&image, &[place(0, 0, 100, 100), place(0, 0, 100, 100)]).unwrap();
        assert_eq!(split.len(), 1);
        assert_eq!(split[0].0.scale_factor, 1.25);
    }

    #[test]
    fn closing_the_picker_is_not_a_failure() {
        use ashpd::desktop::ResponseError::{Cancelled, Other};
        let closed = |desktop, response, millis| {
            was_closed(
                desktop,
                &ashpd::Error::Response(response),
                Duration::from_millis(millis),
            )
        };
        for desktop in [Desktop::Gnome, Desktop::Kde, Desktop::Other] {
            assert!(closed(desktop, Cancelled, 0));
        }
        assert!(closed(Desktop::Gnome, Other, 1500));
        assert!(closed(Desktop::Other, Other, 1500));
        assert!(!closed(Desktop::Kde, Other, 1500));
        assert!(!closed(Desktop::Other, Other, 20));
        assert!(!was_closed(
            Desktop::Gnome,
            &ashpd::Error::NoResponse,
            Duration::from_secs(5)
        ));
    }

    #[test]
    fn a_refusal_names_the_missing_permission_and_where_it_is() {
        for (desktop, place) in [
            (Desktop::Gnome, "Apps → Grab-it"),
            (Desktop::Kde, "Application Permissions → Grab-it"),
            (Desktop::Other, "your desktop's settings"),
        ] {
            let message = desktop.refusal();
            assert!(message.contains("missing the permission"), "{message}");
            assert!(message.contains(place), "{message}");
        }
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
    fn a_shortcut_without_keys_does_not_cost_the_others() {
        let described = |entries: &[(&str, &str)]| {
            entries
                .iter()
                .map(|(key, text)| {
                    (
                        (*key).to_owned(),
                        OwnedValue::from(zbus::zvariant::Str::from(*text)),
                    )
                })
                .collect::<HashMap<_, _>>()
        };
        assert_eq!(
            labels(vec![
                (
                    "capture-region".into(),
                    described(&[("description", "Capture a region")])
                ),
                (
                    "capture-screen".into(),
                    described(&[("trigger_description", "Press <Control>Print")])
                ),
                ("someone-elses".into(), described(&[])),
            ]),
            [
                (HotkeyAction::Capture(Action::Region), String::new()),
                (
                    HotkeyAction::Capture(Action::Screen),
                    "Press <Control>Print".into()
                ),
            ]
        );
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
