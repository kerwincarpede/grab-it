use std::{fs, os::fd::AsFd, path::Path};

use ashpd::desktop::{
    global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut},
    open_uri::OpenFileRequest,
    screenshot::Screenshot,
};
use futures_util::StreamExt;
use image::RgbaImage;

use crate::{
    actions::Action,
    capture::CaptureMode,
    hotkeys::{HotkeyAction, Hotkeys},
};

pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
}

pub async fn screenshot(mode: CaptureMode) -> Result<Option<RgbaImage>, String> {
    let interactive = !matches!(mode, CaptureMode::Screen);
    let response = Screenshot::request()
        .interactive(interactive)
        .modal(true)
        .send()
        .await
        .and_then(|request| request.response());
    let response = match response {
        Ok(response) => response,
        Err(err) if is_cancelled(&err) => return Ok(None),
        Err(err) => return Err(format!("the screenshot portal failed: {err}")),
    };
    let path = response
        .uri()
        .to_file_path()
        .map_err(|()| format!("the portal returned {}, not a file", response.uri()))?;
    let image = image::open(&path)
        .map_err(|err| format!("could not read the portal's screenshot: {err}"))?
        .to_rgba8();
    if let Err(err) = fs::remove_file(&path) {
        eprintln!(
            "Grab-it: could not remove the portal's copy {}: {err}",
            path.display()
        );
    }
    Ok(Some(image))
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
