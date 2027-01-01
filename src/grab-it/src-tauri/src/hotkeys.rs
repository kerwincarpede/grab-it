use std::{
    collections::BTreeMap,
    str::FromStr,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

use crate::rt::AppHandle;
use crate::{
    actions::{self, Action},
    commands::{SettingsState, lock},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Hotkeys {
    pub all_in_one: String,
    pub region: String,
    pub window: String,
    pub screen: String,
    pub text: String,
    pub colour: String,
    pub library: String,
    #[serde(default = "default_steps")]
    pub steps: String,
    #[serde(default)]
    pub scroll: String,
    #[serde(default = "default_record_pause")]
    pub record_pause: String,
    #[serde(default = "default_record_stop")]
    pub record_stop: String,
    #[serde(default)]
    pub record: String,
}

pub fn default_steps() -> String {
    if cfg!(target_os = "macos") {
        "Cmd+Shift+8".into()
    } else {
        "Ctrl+Alt+Shift+PrintScreen".into()
    }
}

pub fn default_record_pause() -> String {
    if cfg!(target_os = "macos") {
        "Ctrl+Cmd+P".into()
    } else {
        "Alt+Shift+P".into()
    }
}

pub fn default_record_stop() -> String {
    if cfg!(target_os = "macos") {
        "Ctrl+Cmd+S".into()
    } else {
        "Alt+Shift+S".into()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    Capture(Action),
    Library,
    PauseRecording,
    StopRecording,
}

pub fn run(app: &AppHandle, action: HotkeyAction) {
    match action {
        HotkeyAction::Capture(action) => actions::start_from_hotkey(app, action),
        HotkeyAction::PauseRecording => crate::record::toggle_pause(app),
        HotkeyAction::StopRecording => {
            crate::record::stop(app);
        }
        HotkeyAction::Library => {
            let app = app.clone();
            std::thread::spawn(move || {
                if let Err(err) = crate::windows::show_library(&app) {
                    eprintln!("Grab-it: {err}");
                }
            });
        }
    }
}

impl Default for Hotkeys {
    fn default() -> Self {
        if cfg!(target_os = "macos") {
            Self {
                all_in_one: "Cmd+Shift+A".into(),
                region: "Cmd+Shift+2".into(),
                window: "Cmd+Shift+W".into(),
                screen: "Cmd+Shift+F".into(),
                text: "Cmd+Shift+1".into(),
                colour: "Cmd+Shift+9".into(),
                library: "Cmd+Shift+0".into(),
                steps: default_steps(),
                scroll: String::new(),
                record_pause: default_record_pause(),
                record_stop: default_record_stop(),
                record: String::new(),
            }
        } else {
            Self {
                all_in_one: "Ctrl+Alt+PrintScreen".into(),
                region: "PrintScreen".into(),
                window: "Alt+PrintScreen".into(),
                screen: "Ctrl+PrintScreen".into(),
                text: "Shift+PrintScreen".into(),
                colour: "Ctrl+Shift+PrintScreen".into(),
                library: "Alt+Shift+PrintScreen".into(),
                steps: default_steps(),
                scroll: String::new(),
                record_pause: default_record_pause(),
                record_stop: default_record_stop(),
                record: String::new(),
            }
        }
    }
}

pub const NO_SUCH_KEY: &str = "this keyboard has no such key";

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn names_no_key(err: &str) -> bool {
    err.contains("Unknown VKCode") || err.contains("Unknown scancode")
}

fn refusal(name: &str, accelerator: &str, err: &str) -> String {
    if err == NO_SUCH_KEY {
        format!("{name} hotkey {accelerator} needs a key this keyboard does not have.")
    } else {
        format!("{name} hotkey {accelerator} is already used by another app.")
    }
}

fn works_everywhere(shortcut: &Shortcut) -> bool {
    let function_key = matches!(
        shortcut.key,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
            | Code::F13
            | Code::F14
            | Code::F15
            | Code::F16
            | Code::F17
            | Code::F18
            | Code::F19
            | Code::F20
            | Code::F21
            | Code::F22
            | Code::F23
            | Code::F24
    );
    function_key
        || matches!(
            shortcut.key,
            Code::PrintScreen | Code::Pause | Code::ScrollLock
        )
        || shortcut
            .mods
            .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER)
}

fn is_erase_key(accelerator: &str) -> bool {
    Shortcut::from_str(accelerator).is_ok_and(|shortcut| {
        shortcut.mods.is_empty() && matches!(shortcut.key, Code::Backspace | Code::Delete)
    })
}

impl Hotkeys {
    pub fn refuse_new_typing_keys(&self, saved: &Hotkeys) -> Result<(), String> {
        for ((_, name, accelerator), (_, _, before)) in
            self.entries().into_iter().zip(saved.entries())
        {
            if accelerator == before {
                continue;
            }
            if Shortcut::from_str(accelerator).is_ok_and(|shortcut| !works_everywhere(&shortcut)) {
                let modifiers = if cfg!(target_os = "macos") {
                    "⌘, ⌥ or ⌃"
                } else {
                    "Ctrl, Alt or Super"
                };
                return Err(format!(
                    "`{accelerator}` would stop working in every other app. Add {modifiers} to the {name} hotkey."
                ));
            }
        }
        Ok(())
    }

    pub fn without_erase_keys(mut self, defaults: &Hotkeys) -> Hotkeys {
        let taken: Vec<Shortcut> = self
            .entries()
            .iter()
            .filter_map(|(_, _, accelerator)| Shortcut::from_str(accelerator).ok())
            .collect();
        let free = |accelerator: &str| {
            accelerator.is_empty()
                || Shortcut::from_str(accelerator).is_ok_and(|shortcut| !taken.contains(&shortcut))
        };
        for (current, default) in [
            (&mut self.all_in_one, &defaults.all_in_one),
            (&mut self.region, &defaults.region),
            (&mut self.window, &defaults.window),
            (&mut self.screen, &defaults.screen),
            (&mut self.text, &defaults.text),
            (&mut self.colour, &defaults.colour),
            (&mut self.library, &defaults.library),
            (&mut self.steps, &defaults.steps),
            (&mut self.scroll, &defaults.scroll),
            (&mut self.record_pause, &defaults.record_pause),
            (&mut self.record_stop, &defaults.record_stop),
            (&mut self.record, &defaults.record),
        ] {
            if is_erase_key(current) && free(default) {
                current.clone_from(default);
            }
        }
        self
    }

    pub fn repeats(&self, accelerator: &str) -> bool {
        let Ok(shortcut) = Shortcut::from_str(accelerator) else {
            return false;
        };
        self.entries()
            .iter()
            .filter(|(_, _, other)| Shortcut::from_str(other).is_ok_and(|other| other == shortcut))
            .count()
            > 1
    }

    pub fn entries(&self) -> [(HotkeyAction, &'static str, &str); 12] {
        use HotkeyAction::{Capture, Library, PauseRecording, StopRecording};
        [
            (
                Capture(Action::AllInOne),
                "Capture & record…",
                self.all_in_one.as_str(),
            ),
            (Capture(Action::Region), "Region", self.region.as_str()),
            (Capture(Action::Window), "Window", self.window.as_str()),
            (Capture(Action::Screen), "Screen", self.screen.as_str()),
            (Capture(Action::Text), "Capture text", self.text.as_str()),
            (
                Capture(Action::Colour),
                "Pick a colour",
                self.colour.as_str(),
            ),
            (Library, "Open library", self.library.as_str()),
            (Capture(Action::Steps), "Step capture", self.steps.as_str()),
            (
                Capture(Action::Scroll),
                "Scrolling capture",
                self.scroll.as_str(),
            ),
            (Capture(Action::Record), "Record", self.record.as_str()),
            (
                PauseRecording,
                "Pause or resume recording",
                self.record_pause.as_str(),
            ),
            (StopRecording, "Stop recording", self.record_stop.as_str()),
        ]
    }

    pub fn validated(&self) -> Result<Hotkeys, String> {
        let trimmed = Hotkeys {
            all_in_one: self.all_in_one.trim().to_owned(),
            region: self.region.trim().to_owned(),
            window: self.window.trim().to_owned(),
            screen: self.screen.trim().to_owned(),
            text: self.text.trim().to_owned(),
            colour: self.colour.trim().to_owned(),
            library: self.library.trim().to_owned(),
            steps: self.steps.trim().to_owned(),
            scroll: self.scroll.trim().to_owned(),
            record_pause: self.record_pause.trim().to_owned(),
            record_stop: self.record_stop.trim().to_owned(),
            record: self.record.trim().to_owned(),
        };
        let mut seen: Vec<(Shortcut, &str)> = Vec::new();
        for (action, name, accelerator) in trimmed.entries() {
            if accelerator.is_empty() && action.may_be_empty() {
                continue;
            }
            if accelerator.is_empty() {
                return Err(format!("Choose a hotkey for {name}."));
            }
            let shortcut = Shortcut::from_str(accelerator)
                .map_err(|_| format!("`{accelerator}` is not a valid hotkey for {name}."))?;
            if let Some((_, other)) = seen.iter().find(|(s, _)| *s == shortcut) {
                return Err(format!("{name} and {other} use the same hotkey."));
            }
            seen.push((shortcut, name));
        }
        Ok(trimmed)
    }
}

#[derive(Default)]
pub struct HotkeyState {
    bound: Mutex<Vec<(Shortcut, HotkeyAction)>>,
    labels: Mutex<BindingLabels>,
    problems: Mutex<Vec<String>>,
    paused: AtomicBool,
    scrolling: Mutex<Option<Instant>>,
    enter: AtomicBool,
    scroll_key_down: AtomicBool,
    #[cfg(target_os = "linux")]
    grabs: std::sync::OnceLock<Result<crate::x11_hotkeys::Grabs, String>>,
    #[cfg(target_os = "linux")]
    desktop: Mutex<Option<crate::desktop_keys::Answer>>,
    recording: AtomicBool,
}

impl HotkeyState {
    fn bound(&self) -> std::sync::MutexGuard<'_, Vec<(Shortcut, HotkeyAction)>> {
        self.bound.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn problems(&self) -> std::sync::MutexGuard<'_, Vec<String>> {
        self.problems.lock().unwrap_or_else(|p| p.into_inner())
    }
}

pub type BindingLabels = BTreeMap<String, String>;

impl HotkeyAction {
    pub fn may_be_empty(self) -> bool {
        matches!(self, Self::Capture(Action::Scroll | Action::Record))
            || self.only_while_recording()
    }

    fn only_while_recording(self) -> bool {
        matches!(self, Self::PauseRecording | Self::StopRecording)
    }

    fn binding_key(self) -> Option<&'static str> {
        match self {
            Self::Capture(Action::AllInOne) => Some("allInOne"),
            Self::Capture(Action::Region) => Some("region"),
            Self::Capture(Action::Window) => Some("window"),
            Self::Capture(Action::Screen) => Some("screen"),
            Self::Capture(Action::Text) => Some("text"),
            Self::Capture(Action::Colour) => Some("colour"),
            Self::Capture(Action::Steps) => Some("steps"),
            Self::Capture(Action::Scroll) => Some("scroll"),
            Self::Capture(Action::Record) => Some("record"),
            Self::Library => Some("library"),
            Self::PauseRecording => Some("recordPause"),
            Self::StopRecording => Some("recordStop"),
            Self::Capture(_) => None,
        }
    }
}

fn native_label(accelerator: &str) -> String {
    accelerator
        .split('+')
        .map(str::trim)
        .map(|key| {
            if cfg!(target_os = "macos") {
                match key.to_ascii_lowercase().as_str() {
                    "cmd" | "command" | "cmdorctrl" | "super" | "commandorcontrol" => "⌘",
                    "shift" => "⇧",
                    "alt" | "option" => "⌥",
                    "ctrl" | "control" => "⌃",
                    _ => key,
                }
            } else if key.eq_ignore_ascii_case("CmdOrCtrl")
                || key.eq_ignore_ascii_case("CommandOrControl")
            {
                "Ctrl"
            } else {
                key
            }
        })
        .collect::<Vec<_>>()
        .join(if cfg!(target_os = "macos") { "" } else { "+" })
}

#[tauri::command]
#[specta::specta]
pub fn effective_hotkeys(state: State<'_, HotkeyState>) -> BindingLabels {
    state
        .labels
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

#[tauri::command]
#[specta::specta]
pub fn hotkey_problems(state: State<'_, HotkeyState>) -> Vec<String> {
    state.problems().clone()
}

fn binding_labels(bindings: Vec<(HotkeyAction, String)>) -> BindingLabels {
    bindings
        .into_iter()
        .filter_map(|(action, label)| {
            if label.trim().is_empty() {
                return None;
            }
            Some((action.binding_key()?.to_owned(), label))
        })
        .collect()
}

fn publish_labels(app: &AppHandle, bindings: Vec<(HotkeyAction, String)>) {
    publish(app, binding_labels(bindings));
}

fn publish(app: &AppHandle, labels: BindingLabels) {
    if let Some(state) = app.try_state::<HotkeyState>() {
        *state.labels.lock().unwrap_or_else(|p| p.into_inner()) = labels.clone();
    }
    crate::tray::set_chooser_binding(app, labels.get("allInOne").map(String::as_str));
    let _ = app.emit("effective-hotkeys-changed", &labels);
}

fn is_paused(app: &AppHandle) -> bool {
    app.try_state::<HotkeyState>()
        .is_some_and(|state| state.paused.load(Ordering::SeqCst))
}

pub fn pause(app: &AppHandle) {
    let Some(state) = app.try_state::<HotkeyState>() else {
        return;
    };
    if state.paused.swap(true, Ordering::SeqCst) {
        return;
    }
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return;
    }
    if let Err(err) = keys::release_all(app) {
        eprintln!("Grab-it: could not pause hotkeys: {err}");
    }
    state.bound().clear();
    publish_labels(app, Vec::new());
    restore_scroll_keys(app);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScrollKey {
    Cancel,
    Finish,
}

fn scroll_keys() -> Vec<(ScrollKey, Shortcut)> {
    let mut keys = vec![
        (ScrollKey::Cancel, Shortcut::new(None, Code::Escape)),
        (ScrollKey::Finish, Shortcut::new(None, Code::Enter)),
    ];
    if !cfg!(target_os = "windows") {
        keys.push((ScrollKey::Finish, Shortcut::new(None, Code::NumpadEnter)));
    }
    keys
}

fn scroll_key(shortcut: &Shortcut) -> Option<ScrollKey> {
    scroll_keys()
        .into_iter()
        .find(|(_, each)| each == shortcut)
        .map(|(key, _)| key)
}

fn on_main(app: &AppHandle, task: impl FnOnce(&AppHandle) + Send + 'static) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || task(&handle)) {
        eprintln!("Grab-it: could not change the shortcuts: {err}");
    }
}

const STARTING_ENTER: Duration = Duration::from_millis(700);
const LONGEST_PRESS: Duration = Duration::from_secs(2);

fn scrolling(state: &HotkeyState) -> std::sync::MutexGuard<'_, Option<Instant>> {
    state.scrolling.lock().unwrap_or_else(|p| p.into_inner())
}

fn hold(state: &HotkeyState, now: Instant) {
    *scrolling(state) = Some(now);
}

fn release(state: &HotkeyState) -> bool {
    state.enter.store(false, Ordering::SeqCst);
    scrolling(state).take().is_some()
}

fn held(state: &HotkeyState) -> bool {
    scrolling(state).is_some()
}

fn started_the_capture(state: &HotkeyState, now: Instant) -> bool {
    scrolling(state).is_some_and(|since| now.duration_since(since) < STARTING_ENTER)
}

pub fn enter_finishes(app: &AppHandle) -> bool {
    app.try_state::<HotkeyState>()
        .is_some_and(|state| state.enter.load(Ordering::SeqCst))
}

pub fn hold_scroll_keys(app: &AppHandle) {
    if let Some(state) = app.try_state::<HotkeyState>() {
        hold(&state, Instant::now());
        restore_scroll_keys(app);
    }
}

pub fn release_scroll_keys(app: &AppHandle) {
    if !app
        .try_state::<HotkeyState>()
        .is_some_and(|state| release(&state))
    {
        return;
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        let state = handle.state::<HotkeyState>();
        let asked = Instant::now();
        while state.scroll_key_down.load(Ordering::SeqCst) && asked.elapsed() < LONGEST_PRESS {
            std::thread::sleep(Duration::from_millis(10));
        }
        on_main(&handle, |app| {
            let state = app.state::<HotkeyState>();
            if held(&state) {
                return;
            }
            state.scroll_key_down.store(false, Ordering::SeqCst);
            for (_, shortcut) in scroll_keys() {
                if let Err(err) = keys::release(app, shortcut) {
                    eprintln!(
                        "Grab-it: could not release {shortcut} after the scrolling capture: {err}"
                    );
                }
            }
        });
    });
}

fn restore_scroll_keys(app: &AppHandle) {
    on_main(app, |app| {
        if let Some(state) = app.try_state::<HotkeyState>()
            && held(&state)
        {
            register_scroll_keys(app, &state);
        }
    });
}

fn register_scroll_keys(app: &AppHandle, state: &HotkeyState) {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return;
    }
    for (_, shortcut) in scroll_keys() {
        let result = keys::hold(app, shortcut);
        if shortcut.key == Code::Enter {
            state.enter.store(result.is_ok(), Ordering::SeqCst);
        }
        if let Err(err) = result {
            eprintln!("Grab-it: could not hold {shortcut} for the scrolling capture: {err}");
        }
    }
}

pub fn hold_recording(app: &AppHandle) {
    on_main(app, |app| {
        let Some(state) = app.try_state::<HotkeyState>() else {
            return;
        };
        state.recording.store(true, Ordering::SeqCst);
        if !is_paused(app) {
            register_recording(app, &state);
        }
    });
}

pub fn release_recording(app: &AppHandle) {
    on_main(app, |app| {
        let Some(state) = app.try_state::<HotkeyState>() else {
            return;
        };
        if !state.recording.swap(false, Ordering::SeqCst) {
            return;
        }
        let mut released = Vec::new();
        state.bound().retain(|(shortcut, action)| {
            if action.only_while_recording() {
                released.push(*shortcut);
            }
            !action.only_while_recording()
        });
        for shortcut in released {
            if let Err(err) = keys::release(app, shortcut) {
                eprintln!("Grab-it: could not release a recording hotkey: {err}");
            }
        }
        let mut labels = effective_hotkeys(state);
        labels.retain(|key, _| key != "recordPause" && key != "recordStop");
        publish(app, labels);
    });
}

fn register_recording(app: &AppHandle, state: &HotkeyState) {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return;
    }
    let Some(settings) = app.try_state::<SettingsState>() else {
        return;
    };
    let hotkeys = lock(&settings).get().hotkeys.clone();
    let mut held = Vec::new();
    for (action, name, accelerator) in hotkeys.entries() {
        if !action.only_while_recording() {
            continue;
        }
        let Ok(shortcut) = Shortcut::from_str(accelerator) else {
            continue;
        };
        if state.bound().iter().any(|(bound, _)| *bound == shortcut) {
            continue;
        }
        match keys::hold(app, shortcut) {
            Ok(()) => {
                state.bound().push((shortcut, action));
                held.push((action, native_label(accelerator)));
            }
            Err(err) => eprintln!("Grab-it: {name} hotkey `{accelerator}`: {err}"),
        }
    }
    let mut labels = state
        .labels
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    labels.extend(binding_labels(held));
    publish(app, labels);
}

pub fn resume(app: &AppHandle) {
    let Some(state) = app.try_state::<HotkeyState>() else {
        return;
    };
    if !state.paused.swap(false, Ordering::SeqCst) {
        return;
    }
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return;
    }
    let Some(settings) = app.try_state::<SettingsState>() else {
        return;
    };
    let hotkeys = lock(&settings).get().hotkeys.clone();
    for problem in apply(app, &hotkeys) {
        eprintln!("Grab-it: {problem}");
    }
}

#[tauri::command]
#[specta::specta]
pub fn pause_hotkeys(app: AppHandle) {
    pause(&app);
}

#[tauri::command]
#[specta::specta]
pub fn resume_hotkeys(app: AppHandle) {
    resume(&app);
}

fn press_scroll_key(app: &AppHandle, key: ScrollKey) {
    match key {
        ScrollKey::Cancel => crate::scroll::cancel_running(app),
        ScrollKey::Finish => {
            let starting = app
                .try_state::<HotkeyState>()
                .is_some_and(|state| started_the_capture(&state, Instant::now()));
            if !starting {
                crate::scroll::finish_running(app);
            }
        }
    }
}

fn pressed(app: &AppHandle, shortcut: &Shortcut) {
    if let Some(key) = scroll_key(shortcut) {
        press_scroll_key(app, key);
        return;
    }
    if is_paused(app) {
        return;
    }
    let action = app.try_state::<HotkeyState>().and_then(|state| {
        state
            .bound()
            .iter()
            .find(|(s, _)| s == shortcut)
            .map(|(_, action)| *action)
    });
    if let Some(action) = action {
        run(app, action);
    }
}

#[cfg(target_os = "linux")]
mod keys {
    use tauri::Manager;
    use tauri_plugin_global_shortcut::Shortcut;

    use super::{HotkeyState, pressed};
    use crate::{rt::AppHandle, x11_hotkeys::Grabs};

    fn with<T>(app: &AppHandle, act: impl FnOnce(&Grabs) -> T) -> Result<T, String> {
        let state = app
            .try_state::<HotkeyState>()
            .ok_or("hotkeys are not ready")?;
        let grabs = state.grabs.get_or_init(|| {
            let app = app.clone();
            Grabs::start(move |shortcut| pressed(&app, &shortcut))
        });
        grabs.as_ref().map(act).map_err(Clone::clone)
    }

    pub fn hold(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
        with(app, |grabs| grabs.grab(shortcut))?
    }

    pub fn release(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
        with(app, |grabs| grabs.release(shortcut))
    }

    pub fn release_all(app: &AppHandle) -> Result<(), String> {
        with(app, Grabs::release_all)
    }
}

#[cfg(not(target_os = "linux"))]
mod keys {
    use tauri::Manager;
    use tauri_plugin_global_shortcut::{GlobalShortcut, Shortcut};

    use crate::rt::{AppHandle, Rt};

    fn plugin(app: &AppHandle) -> Result<tauri::State<'_, GlobalShortcut<Rt>>, String> {
        app.try_state()
            .ok_or_else(|| "hotkeys are not ready".into())
    }

    pub fn hold(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
        let plugin = plugin(app)?;
        if plugin.is_registered(shortcut) {
            return Ok(());
        }
        plugin.register(shortcut).map_err(|err| {
            let err = err.to_string();
            if super::names_no_key(&err) {
                super::NO_SUCH_KEY.into()
            } else {
                err
            }
        })
    }

    pub fn release(app: &AppHandle, shortcut: Shortcut) -> Result<(), String> {
        let plugin = plugin(app)?;
        if !plugin.is_registered(shortcut) {
            return Ok(());
        }
        plugin.unregister(shortcut).map_err(|err| err.to_string())
    }

    pub fn release_all(app: &AppHandle) -> Result<(), String> {
        plugin(app)?.unregister_all().map_err(|err| err.to_string())
    }
}

#[cfg(not(target_os = "linux"))]
pub fn plugin() -> crate::rt::TauriPlugin {
    use tauri_plugin_global_shortcut::{Builder, ShortcutState};
    Builder::new()
        .with_handler(|app, shortcut, event| {
            let down = event.state == ShortcutState::Pressed;
            if scroll_key(shortcut).is_some()
                && let Some(state) = app.try_state::<HotkeyState>()
            {
                state.scroll_key_down.store(down, Ordering::SeqCst);
            }
            if down {
                pressed(app, shortcut);
            }
        })
        .build()
}

pub fn apply(app: &AppHandle, hotkeys: &Hotkeys) -> Vec<String> {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        return review_desktop(app, hotkeys);
    }

    if let Err(err) = keys::release_all(app) {
        eprintln!("Grab-it: could not clear hotkeys: {err}");
    }
    let recording = app
        .try_state::<HotkeyState>()
        .is_some_and(|state| state.recording.load(Ordering::SeqCst));
    let mut problems = Vec::new();
    let mut taken = false;
    let mut bound = Vec::new();
    let mut labels = Vec::new();
    for (action, name, accelerator) in hotkeys.entries() {
        if accelerator.trim().is_empty() && action.may_be_empty() {
            continue;
        }
        let shortcut = match Shortcut::from_str(accelerator) {
            Ok(shortcut) => shortcut,
            Err(err) => {
                eprintln!("Grab-it: {name} hotkey `{accelerator}`: {err}");
                problems.push(format!("{name} hotkey `{accelerator}` is not valid."));
                continue;
            }
        };
        match keys::hold(app, shortcut) {
            Ok(()) if action.only_while_recording() && !recording => {
                if let Err(err) = keys::release(app, shortcut) {
                    eprintln!("Grab-it: could not release {name}: {err}");
                }
            }
            Ok(()) => {
                bound.push((shortcut, action));
                labels.push((action, native_label(accelerator)));
            }
            Err(err) => {
                eprintln!("Grab-it: {name} hotkey `{accelerator}`: {err}");
                taken |= err != NO_SUCH_KEY;
                problems.push(refusal(name, accelerator, &err));
            }
        }
    }
    let shown = with_advice(&problems, taken);
    if let Some(state) = app.try_state::<HotkeyState>() {
        *state.bound() = bound;
        *state.problems() = shown.clone();
    }
    publish_labels(app, labels);
    restore_scroll_keys(app);
    shown
}

fn with_advice(problems: &[String], taken: bool) -> Vec<String> {
    let mut shown = problems.to_vec();
    if !shown.is_empty() {
        shown.push(
            if taken {
                "Close that app and press Save hotkeys to try again, or pick other keys."
            } else {
                "Pick other keys."
            }
            .into(),
        );
    }
    shown
}

#[cfg(target_os = "linux")]
fn review_desktop(app: &AppHandle, hotkeys: &Hotkeys) -> Vec<String> {
    use crate::{desktop_keys, portal::Desktop};

    let Some(state) = app.try_state::<HotkeyState>() else {
        return Vec::new();
    };
    let desktop = Desktop::current();
    let answer = state
        .desktop
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let Some(answer) = answer else {
        return state.problems().clone();
    };
    let held = desktop_keys::held_by_desktop(desktop);
    let review = desktop_keys::review(desktop, hotkeys, &answer, &held);
    *state.problems() = review.problems.clone();
    publish_labels(app, review.labels);
    let mut shown = review.problems;
    if review.unreadable {
        shown.push(desktop_keys::change_there_too(desktop));
    }
    shown
}

pub fn start(app: &AppHandle, hotkeys: &Hotkeys) {
    #[cfg(target_os = "linux")]
    if crate::portal::is_wayland() {
        let handle = app.clone();
        let hotkeys = hotkeys.clone();
        tauri::async_runtime::spawn(async move {
            let on_press = |action: HotkeyAction| {
                if !is_paused(&handle) {
                    run(&handle, action);
                }
            };
            let on_bound = |answer| {
                let Some(state) = handle.try_state::<HotkeyState>() else {
                    return;
                };
                *state.desktop.lock().unwrap_or_else(|p| p.into_inner()) = Some(answer);
                if let Some(settings) = handle.try_state::<SettingsState>() {
                    let hotkeys = lock(&settings).get().hotkeys.clone();
                    review_desktop(&handle, &hotkeys);
                }
            };
            if let Err(err) = crate::portal::run_global_shortcuts(hotkeys, on_press, on_bound).await
            {
                eprintln!("Grab-it: {err}. Use the tray menu to capture.");
                if let Some(state) = handle.try_state::<HotkeyState>() {
                    *state.desktop.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    *state.problems() = vec![format!(
                        "Your desktop did not take Grab-it's hotkeys, so use the tray menu to capture. ({err})"
                    )];
                }
            }
            publish_labels(&handle, Vec::new());
        });
        return;
    }

    for problem in apply(app, hotkeys) {
        eprintln!("Grab-it: {problem}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_keys_are_held_only_while_a_scrolling_capture_runs() {
        let state = HotkeyState::default();
        assert!(!held(&state));
        assert!(!release(&state));
        hold(&state, Instant::now());
        state.enter.store(true, Ordering::SeqCst);
        assert!(held(&state));
        assert!(release(&state));
        assert!(!held(&state));
        assert!(!state.enter.load(Ordering::SeqCst));
        assert!(!release(&state));
    }

    #[test]
    fn esc_cancels_and_enter_finishes_only_as_bare_keys() {
        let key = |accelerator: &str| scroll_key(&Shortcut::from_str(accelerator).unwrap());
        assert_eq!(key("Escape"), Some(ScrollKey::Cancel));
        assert_eq!(key("Enter"), Some(ScrollKey::Finish));
        if !cfg!(target_os = "windows") {
            assert_eq!(key("NumpadEnter"), Some(ScrollKey::Finish));
        }
        for other in ["Shift+Escape", "Shift+Enter", "Ctrl+Enter", "Space"] {
            assert_eq!(key(other), None, "{other}");
        }
    }

    #[test]
    fn the_enter_that_started_the_capture_does_not_finish_it() {
        let state = HotkeyState::default();
        let start = Instant::now();
        assert!(!started_the_capture(&state, start));
        hold(&state, start);
        assert!(started_the_capture(&state, start + STARTING_ENTER / 2));
        assert!(!started_the_capture(&state, start + STARTING_ENTER));
    }

    #[test]
    fn defaults_are_valid_and_distinct() {
        let defaults = Hotkeys::default();
        assert_eq!(defaults.validated(), Ok(defaults.clone()));
        if cfg!(target_os = "macos") {
            assert_eq!(defaults.region, "Cmd+Shift+2");
            assert_eq!(defaults.all_in_one, "Cmd+Shift+A");
            assert_eq!(defaults.steps, "Cmd+Shift+8");
        } else {
            assert_eq!(defaults.all_in_one, "Ctrl+Alt+PrintScreen");
            assert_eq!(defaults.region, "PrintScreen");
            assert_eq!(defaults.window, "Alt+PrintScreen");
            assert_eq!(defaults.screen, "Ctrl+PrintScreen");
            assert_eq!(defaults.text, "Shift+PrintScreen");
            assert_eq!(defaults.colour, "Ctrl+Shift+PrintScreen");
            assert_eq!(defaults.library, "Alt+Shift+PrintScreen");
            assert_eq!(defaults.steps, "Ctrl+Alt+Shift+PrintScreen");
        }
        assert!(defaults.entries().iter().any(|(action, name, _)| *action
            == HotkeyAction::Capture(Action::Steps)
            && *name == "Step capture"));
    }

    #[test]
    fn hints_only_include_live_bindings_and_preserve_desktop_labels() {
        let bindings = binding_labels(vec![
            (
                HotkeyAction::Capture(Action::AllInOne),
                "Desktop shortcut A".into(),
            ),
            (HotkeyAction::Capture(Action::Screen), String::new()),
        ]);
        assert_eq!(
            bindings,
            BTreeMap::from([("allInOne".into(), "Desktop shortcut A".into())])
        );
        let expected = if cfg!(target_os = "macos") {
            "⌘⇧2"
        } else {
            "Ctrl+Shift+2"
        };
        assert_eq!(native_label("CmdOrCtrl+Shift+2"), expected);
    }

    #[test]
    fn scrolling_capture_has_no_hotkey_by_default_and_may_stay_empty() {
        let defaults = Hotkeys::default();
        assert_eq!(defaults.scroll, "");
        assert_eq!(defaults.validated().unwrap().scroll, "");
        let blank = Hotkeys {
            scroll: "  ".into(),
            ..Hotkeys::default()
        };
        assert_eq!(blank.validated().unwrap().scroll, "");
        let mut old = serde_json::to_value(Hotkeys::default()).unwrap();
        old.as_object_mut().unwrap().remove("scroll");
        let loaded: Hotkeys = serde_json::from_value(old).unwrap();
        assert_eq!(loaded.scroll, "");
    }

    #[test]
    fn record_has_no_hotkey_until_one_is_chosen_and_old_settings_still_load() {
        let defaults = Hotkeys::default();
        assert_eq!(defaults.record, "");
        assert_eq!(defaults.validated().unwrap().record, "");
        let mut old = serde_json::to_value(&defaults).unwrap();
        old.as_object_mut().unwrap().remove("record");
        assert_eq!(serde_json::from_value::<Hotkeys>(old).unwrap(), defaults);
        let chosen = Hotkeys {
            record: " Ctrl+Alt+R ".into(),
            ..defaults
        };
        let chosen = chosen.validated().unwrap();
        let (action, name, keys) = chosen
            .entries()
            .into_iter()
            .find(|(action, _, _)| *action == HotkeyAction::Capture(Action::Record))
            .unwrap();
        assert_eq!((name, keys), ("Record", "Ctrl+Alt+R"));
        assert_eq!(action.binding_key(), Some("record"));
        assert!(!action.only_while_recording());
    }

    #[test]
    fn a_new_hotkey_needs_a_modifier_unless_nobody_types_with_the_key() {
        let saved = Hotkeys::default();
        let with = |region: &str| Hotkeys {
            region: region.into(),
            ..saved.clone()
        };
        for refused in [
            "S",
            "Shift+S",
            "Enter",
            "Space",
            "Backspace",
            "Shift+Delete",
            "Up",
            "Insert",
            "Shift+Insert",
        ] {
            let message = with(refused).refuse_new_typing_keys(&saved).unwrap_err();
            assert!(
                message.contains(refused) && message.contains("Region"),
                "{message}"
            );
        }
        for kept in [
            "PrintScreen",
            "Shift+PrintScreen",
            "Pause",
            "ScrollLock",
            "Shift+Pause",
            "F9",
            "Shift+F24",
            "Ctrl+S",
            "Alt+Up",
            "Super+2",
        ] {
            assert_eq!(with(kept).refuse_new_typing_keys(&saved), Ok(()), "{kept}");
        }
    }

    #[test]
    fn a_saved_typing_key_does_not_stop_other_hotkeys_changing() {
        let saved = Hotkeys {
            scroll: "S".into(),
            ..Hotkeys::default()
        };
        let next = Hotkeys {
            region: "Ctrl+Shift+R".into(),
            ..saved.clone()
        };
        assert_eq!(next.refuse_new_typing_keys(&saved), Ok(()));
    }

    #[test]
    fn recording_hotkeys_may_stay_empty_and_are_marked_as_only_while_recording() {
        let none = Hotkeys {
            record_pause: " ".into(),
            record_stop: String::new(),
            ..Hotkeys::default()
        };
        let validated = none.validated().unwrap();
        assert_eq!(validated.record_pause, "");
        let held: Vec<_> = none
            .entries()
            .into_iter()
            .filter(|(action, _, _)| action.only_while_recording())
            .map(|(action, _, _)| action.binding_key().unwrap())
            .collect();
        assert_eq!(held, ["recordPause", "recordStop"]);
    }

    #[test]
    fn a_hotkey_used_twice_is_noticed_however_it_is_written() {
        let hotkeys = Hotkeys {
            region: "shift+ctrl+r".into(),
            screen: "Ctrl+Shift+R".into(),
            ..Hotkeys::default()
        };
        assert!(hotkeys.repeats("Ctrl+Shift+R"));
        assert!(!hotkeys.repeats(&hotkeys.window));
        assert!(!hotkeys.repeats(""));
    }

    #[test]
    fn problems_come_with_what_to_do_about_them() {
        assert!(with_advice(&[], false).is_empty());
        let shown = with_advice(&["Region is taken".into()], true);
        assert_eq!(shown[0], "Region is taken");
        assert!(shown[1].contains("press Save hotkeys to try again"));
        let shown = with_advice(&["Region has no key".into()], false);
        assert_eq!(shown[1], "Pick other keys.");
    }

    #[test]
    fn a_key_the_keyboard_lacks_is_not_blamed_on_another_app() {
        assert_eq!(
            refusal("Region", "F13", NO_SUCH_KEY),
            "Region hotkey F13 needs a key this keyboard does not have."
        );
        assert_eq!(
            refusal("Region", "F9", "another app already uses it"),
            "Region hotkey F9 is already used by another app."
        );
        assert!(names_no_key(
            "Unable to register hotkey: Unknown scancode for F21"
        ));
        assert!(!names_no_key("HotKey already registered: F9"));
    }

    #[test]
    fn hotkeys_that_could_not_be_taken_come_back_with_what_to_do() {
        #[cfg(target_os = "linux")]
        if crate::portal::is_wayland() {
            return;
        }
        let app = tauri::test::mock_app();
        let shown = apply(app.handle(), &Hotkeys::default());
        assert!(shown[0].ends_with("is already used by another app."));
        assert!(shown.last().unwrap().contains("or pick other keys"));
    }

    #[test]
    fn hotkeys_are_trimmed() {
        let hotkeys = Hotkeys {
            region: "  Ctrl+Shift+R ".into(),
            ..Hotkeys::default()
        };
        assert_eq!(hotkeys.validated().unwrap().region, "Ctrl+Shift+R");
    }

    #[test]
    fn empty_invalid_and_duplicate_hotkeys_are_rejected() {
        let empty = Hotkeys {
            window: " ".into(),
            ..Hotkeys::default()
        };
        assert_eq!(empty.validated(), Err("Choose a hotkey for Window.".into()));

        let invalid = Hotkeys {
            screen: "Ctrl+Nope".into(),
            ..Hotkeys::default()
        };
        assert!(invalid.validated().unwrap_err().contains("Ctrl+Nope"));

        let duplicate = Hotkeys {
            region: "Ctrl+Shift+S".into(),
            window: "shift+ctrl+s".into(),
            screen: "PrintScreen".into(),
            ..Hotkeys::default()
        };
        assert_eq!(
            duplicate.validated(),
            Err("Window and Region use the same hotkey.".into())
        );

        let tool_clash = Hotkeys {
            colour: Hotkeys::default().text,
            ..Hotkeys::default()
        };
        assert_eq!(
            tool_clash.validated(),
            Err("Pick a colour and Capture text use the same hotkey.".into())
        );

        let all_in_one_clash = Hotkeys {
            all_in_one: Hotkeys::default().region,
            ..Hotkeys::default()
        };
        assert_eq!(
            all_in_one_clash.validated(),
            Err("Region and Capture & record… use the same hotkey.".into())
        );

        let scroll_clash = Hotkeys {
            scroll: Hotkeys::default().region,
            ..Hotkeys::default()
        };
        assert_eq!(
            scroll_clash.validated(),
            Err("Scrolling capture and Region use the same hotkey.".into())
        );

        let library_clash = Hotkeys {
            library: Hotkeys::default().region,
            ..Hotkeys::default()
        };
        assert_eq!(
            library_clash.validated(),
            Err("Open library and Region use the same hotkey.".into())
        );
    }
}
