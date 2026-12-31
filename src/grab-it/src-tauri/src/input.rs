use std::{
    sync::{Mutex, MutexGuard, mpsc},
    time::{Duration, Instant},
};

use rdev::{Button, EventType, Key};

use crate::keyboard_layout::{self, Legend, Lookup};

const START_TIMEOUT: Duration = Duration::from_millis(300);
const ALT_GR_CONTROL: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, PartialEq)]
pub struct InputEvent {
    pub at: Instant,
    pub kind: InputKind,
    pub position: Option<(f64, f64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputKind {
    Click,
    Keys(String),
    Typed { character: char, label: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStyle {
    Mac,
    Words { logo: &'static str },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    Meta,
    Control,
    Alt,
    AltGr,
    Shift,
}

const MAC_ORDER: [Modifier; 4] = [
    Modifier::Meta,
    Modifier::Control,
    Modifier::Alt,
    Modifier::Shift,
];
const WORDS_ORDER: [Modifier; 5] = [
    Modifier::Control,
    Modifier::Alt,
    Modifier::AltGr,
    Modifier::Shift,
    Modifier::Meta,
];

fn modifier(key: Key) -> Option<Modifier> {
    match key {
        Key::MetaLeft | Key::MetaRight => Some(Modifier::Meta),
        Key::ControlLeft | Key::ControlRight => Some(Modifier::Control),
        Key::Alt | Key::AltGr => Some(Modifier::Alt),
        Key::ShiftLeft | Key::ShiftRight => Some(Modifier::Shift),
        _ => None,
    }
}

impl KeyStyle {
    const WINDOWS: Self = Self::Words { logo: "Win" };

    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::Mac
        } else if cfg!(target_os = "windows") {
            Self::WINDOWS
        } else {
            Self::Words { logo: "Super" }
        }
    }

    fn modifier_name(self, modifier: Modifier) -> &'static str {
        match (self, modifier) {
            (Self::Mac, Modifier::Meta) => "⌘",
            (Self::Mac, Modifier::Control) => "⌃",
            (Self::Mac, Modifier::Alt | Modifier::AltGr) => "⌥",
            (Self::Mac, Modifier::Shift) => "⇧",
            (Self::Words { logo }, Modifier::Meta) => logo,
            (Self::Words { .. }, Modifier::Control) => "Ctrl",
            (Self::Words { .. }, Modifier::Alt) => "Alt",
            (Self::Words { .. }, Modifier::AltGr) => "AltGr",
            (Self::Words { .. }, Modifier::Shift) => "Shift",
        }
    }

    pub fn key_name(self, key: Key) -> Option<&'static str> {
        let mac = self == Self::Mac;
        let pick = |symbol: &'static str, word: &'static str| if mac { symbol } else { word };
        Some(match key {
            Key::KeyA => "A",
            Key::KeyB => "B",
            Key::KeyC => "C",
            Key::KeyD => "D",
            Key::KeyE => "E",
            Key::KeyF => "F",
            Key::KeyG => "G",
            Key::KeyH => "H",
            Key::KeyI => "I",
            Key::KeyJ => "J",
            Key::KeyK => "K",
            Key::KeyL => "L",
            Key::KeyM => "M",
            Key::KeyN => "N",
            Key::KeyO => "O",
            Key::KeyP => "P",
            Key::KeyQ => "Q",
            Key::KeyR => "R",
            Key::KeyS => "S",
            Key::KeyT => "T",
            Key::KeyU => "U",
            Key::KeyV => "V",
            Key::KeyW => "W",
            Key::KeyX => "X",
            Key::KeyY => "Y",
            Key::KeyZ => "Z",
            Key::Num0 | Key::Kp0 => "0",
            Key::Num1 | Key::Kp1 => "1",
            Key::Num2 | Key::Kp2 => "2",
            Key::Num3 | Key::Kp3 => "3",
            Key::Num4 | Key::Kp4 => "4",
            Key::Num5 | Key::Kp5 => "5",
            Key::Num6 | Key::Kp6 => "6",
            Key::Num7 | Key::Kp7 => "7",
            Key::Num8 | Key::Kp8 => "8",
            Key::Num9 | Key::Kp9 => "9",
            Key::BackQuote => "`",
            Key::Minus | Key::KpMinus => "-",
            Key::Equal => "=",
            Key::KpPlus => "+",
            Key::KpMultiply => "*",
            Key::KpDivide => "/",
            Key::LeftBracket => "[",
            Key::RightBracket => "]",
            Key::SemiColon => ";",
            Key::Quote => "'",
            Key::BackSlash | Key::IntlBackslash => "\\",
            Key::Comma => ",",
            Key::Dot => ".",
            Key::Slash => "/",
            Key::F1 => "F1",
            Key::F2 => "F2",
            Key::F3 => "F3",
            Key::F4 => "F4",
            Key::F5 => "F5",
            Key::F6 => "F6",
            Key::F7 => "F7",
            Key::F8 => "F8",
            Key::F9 => "F9",
            Key::F10 => "F10",
            Key::F11 => "F11",
            Key::F12 => "F12",
            Key::F13 => "F13",
            Key::F14 => "F14",
            Key::F15 => "F15",
            Key::F16 => "F16",
            Key::F17 => "F17",
            Key::F18 => "F18",
            Key::F19 => "F19",
            Key::F20 => "F20",
            Key::F21 => "F21",
            Key::F22 => "F22",
            Key::F23 => "F23",
            Key::F24 => "F24",
            Key::Return | Key::KpReturn => pick("↩", "Enter"),
            Key::Backspace => pick("⌫", "Backspace"),
            Key::Delete | Key::KpDelete => pick("⌦", "Delete"),
            Key::Tab => pick("⇥", "Tab"),
            Key::Escape => pick("esc", "Esc"),
            Key::Space => "Space",
            Key::CapsLock => pick("⇪", "Caps Lock"),
            Key::LeftArrow => pick("←", "Left"),
            Key::RightArrow => pick("→", "Right"),
            Key::UpArrow => pick("↑", "Up"),
            Key::DownArrow => pick("↓", "Down"),
            Key::Home => pick("↖", "Home"),
            Key::End => pick("↘", "End"),
            Key::PageUp => pick("⇞", "Page Up"),
            Key::PageDown => pick("⇟", "Page Down"),
            Key::Insert => "Insert",
            Key::PrintScreen => "Print Screen",
            Key::ScrollLock => "Scroll Lock",
            Key::Pause => "Pause",
            Key::NumLock => "Num Lock",
            _ => return None,
        })
    }

    fn label(self, held: &Held, key: Key, legend: Option<Legend>) -> Option<String> {
        let printed = legend.and_then(printed);
        let name = match &printed {
            Some(printed) => printed.as_str(),
            None => self.key_name(key)?,
        };
        let order: &[Modifier] = match self {
            Self::Mac => &MAC_ORDER,
            Self::Words { .. } => &WORDS_ORDER,
        };
        let mut parts: Vec<&str> = order
            .iter()
            .filter(|modifier| held.is_down(**modifier))
            .map(|modifier| self.modifier_name(*modifier))
            .collect();
        parts.push(name);
        Some(parts.join(" "))
    }

    fn typed(self, held: &Held, key: Key, legend: Option<Legend>) -> Option<char> {
        let shortcut = [
            Modifier::Meta,
            Modifier::Control,
            Modifier::Alt,
            Modifier::AltGr,
        ];
        if shortcut.into_iter().any(|modifier| held.is_down(modifier)) {
            return None;
        }
        if key == Key::Space {
            return Some(' ');
        }
        let name = legend.and_then(printed);
        let mut name = match &name {
            Some(printed) => printed.as_str(),
            None => self.key_name(key)?,
        }
        .chars();
        let character = name.next().filter(|_| name.next().is_none())?;
        let writes = character.is_alphanumeric() || character.is_ascii_punctuation();
        let known = character.is_alphabetic() || !held.is_down(Modifier::Shift);
        (writes && known).then_some(character)
    }
}

fn printed(legend: Legend) -> Option<String> {
    let Legend::Character(character) = legend else {
        return None;
    };
    let mut upper = character.to_uppercase();
    let capital = upper.next().filter(|_| upper.next().is_none());
    capital
        .into_iter()
        .chain([character])
        .find(|c| !c.is_whitespace() && crate::frame_overlays::can_draw(*c))
        .map(String::from)
}

#[derive(Debug, Clone, Default)]
struct Held {
    keys: Vec<Key>,
    alt_gr: bool,
    control_at: Option<Instant>,
}

impl Held {
    fn press(&mut self, key: Key, at: Instant, style: KeyStyle, legend: Option<Legend>) {
        if key == Key::ControlLeft && !self.keys.contains(&key) {
            self.control_at = Some(at);
        }
        if key == Key::AltGr {
            let sent_with_control = style == KeyStyle::WINDOWS
                && self
                    .control_at
                    .is_some_and(|control| at.duration_since(control) < ALT_GR_CONTROL);
            if sent_with_control {
                self.release(Key::ControlLeft);
            }
            let repeated = self.keys.contains(&key);
            self.alt_gr =
                sent_with_control || legend == Some(Legend::AltGr) || (repeated && self.alt_gr);
        }
        if !self.keys.contains(&key) {
            self.keys.push(key);
        }
    }

    fn release(&mut self, key: Key) {
        self.keys.retain(|held| *held != key);
    }

    fn is_down(&self, wanted: Modifier) -> bool {
        self.keys.iter().any(|key| {
            let held = match key {
                Key::AltGr if self.alt_gr => Some(Modifier::AltGr),
                key => modifier(*key),
            };
            held == Some(wanted)
        })
    }
}

#[derive(Debug, Clone)]
pub struct Collector {
    clicks: bool,
    keys: bool,
    style: KeyStyle,
    legend: Lookup,
    held: Held,
    pointer: Option<(f64, f64)>,
    events: Vec<InputEvent>,
}

impl Collector {
    pub fn new(clicks: bool, keys: bool, style: KeyStyle, legend: Lookup) -> Self {
        Self {
            clicks,
            keys,
            style,
            legend,
            held: Held::default(),
            pointer: None,
            events: Vec::new(),
        }
    }

    pub fn add(&mut self, event: &EventType, at: Instant, secure_input: bool) {
        match *event {
            EventType::ButtonPress(Button::Left | Button::Right | Button::Middle)
                if self.clicks =>
            {
                self.events.push(InputEvent {
                    at,
                    kind: InputKind::Click,
                    position: self.pointer,
                });
            }
            EventType::MouseMove { x, y } => self.pointer = Some((x, y)),
            EventType::KeyPress(key) if modifier(key).is_some() => {
                let legend = (key == Key::AltGr && self.keys)
                    .then(|| (self.legend)(key))
                    .flatten();
                self.held.press(key, at, self.style, legend);
            }
            EventType::KeyRelease(key) if modifier(key).is_some() => self.held.release(key),
            EventType::KeyPress(key) if self.keys && !secure_input => {
                let legend = (self.legend)(key);
                if let Some(label) = self.style.label(&self.held, key, legend) {
                    let kind = match self.style.typed(&self.held, key, legend) {
                        Some(character) => InputKind::Typed { character, label },
                        None => InputKind::Keys(label),
                    };
                    self.events.push(InputEvent {
                        at,
                        kind,
                        position: None,
                    });
                }
            }
            _ => {}
        }
    }

    pub fn take(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.events)
    }
}

#[cfg(target_os = "macos")]
pub fn secure_input() -> bool {
    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn IsSecureEventInputEnabled() -> u8;
    }
    unsafe { IsSecureEventInputEnabled() != 0 }
}

#[cfg(not(target_os = "macos"))]
pub fn secure_input() -> bool {
    false
}

static SINK: Mutex<Option<Collector>> = Mutex::new(None);
static LISTENING: Mutex<bool> = Mutex::new(false);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct Capture(());

impl Capture {
    pub fn start(clicks: bool, keys: bool) -> Result<Self, String> {
        listen()?;
        if keys {
            keyboard_layout::refresh();
        }
        *lock(&SINK) = Some(Collector::new(
            clicks,
            keys,
            KeyStyle::current(),
            keyboard_layout::legend,
        ));
        Ok(Self(()))
    }

    #[cfg(test)]
    pub(crate) fn with_events(events: &[EventType]) -> Self {
        let mut collector = Collector::new(true, true, KeyStyle::current(), |_| None);
        for event in events {
            collector.add(event, Instant::now(), false);
        }
        *lock(&SINK) = Some(collector);
        Self(())
    }

    pub fn take(&self) -> Vec<InputEvent> {
        lock(&SINK)
            .as_mut()
            .map(Collector::take)
            .unwrap_or_default()
    }

    pub fn has_events(&self) -> bool {
        lock(&SINK)
            .as_ref()
            .is_some_and(|collector| !collector.events.is_empty())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        *lock(&SINK) = None;
    }
}

fn listen() -> Result<(), String> {
    let mut listening = lock(&LISTENING);
    if *listening {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    rdev::set_is_main_thread(false);
    let (failed, failure) = mpsc::channel();
    std::thread::Builder::new()
        .name("grab-it-input".into())
        .spawn(move || {
            let result = rdev::listen(|event| {
                let at = Instant::now();
                let mut sink = lock(&SINK);
                if let Some(collector) = sink.as_mut() {
                    let secure =
                        matches!(event.event_type, EventType::KeyPress(_)) && secure_input();
                    collector.add(&event.event_type, at, secure);
                    if collector.keys && matches!(event.event_type, EventType::KeyRelease(_)) {
                        keyboard_layout::refresh();
                    }
                }
            });
            *lock(&LISTENING) = false;
            let why = match result {
                Ok(()) => "the input listener stopped".to_owned(),
                Err(err) => format!("could not watch the mouse and keyboard: {err:?}"),
            };
            let _ = failed.send(why);
        })
        .map_err(|err| format!("could not start the input listener: {err}"))?;
    *listening = true;
    drop(listening);
    match failure.recv_timeout(START_TIMEOUT) {
        Ok(why) => Err(why),
        Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: KeyStyle = KeyStyle::Words { logo: "Super" };

    fn us(_: Key) -> Option<Legend> {
        None
    }

    fn labels(collector: &mut Collector) -> Vec<String> {
        collector
            .take()
            .into_iter()
            .filter_map(|event| match event.kind {
                InputKind::Keys(label) | InputKind::Typed { label, .. } => Some(label),
                InputKind::Click => None,
            })
            .collect()
    }

    fn press(collector: &mut Collector, keys: &[Key], secure: bool) {
        let at = Instant::now();
        for key in keys {
            collector.add(&EventType::KeyPress(*key), at, secure);
        }
        for key in keys.iter().rev() {
            collector.add(&EventType::KeyRelease(*key), at, secure);
        }
    }

    #[test]
    fn shortcuts_are_written_as_symbols_on_macos_and_words_elsewhere() {
        let shortcut = [Key::MetaLeft, Key::ShiftLeft, Key::Num4];
        let mut mac = Collector::new(false, true, KeyStyle::Mac, us);
        press(&mut mac, &shortcut, false);
        assert_eq!(labels(&mut mac), ["⌘ ⇧ 4"]);

        let mut linux = Collector::new(false, true, WORDS, us);
        press(
            &mut linux,
            &[Key::ControlLeft, Key::ShiftRight, Key::Num4],
            false,
        );
        press(&mut linux, &shortcut, false);
        assert_eq!(labels(&mut linux), ["Ctrl Shift 4", "Shift Super 4"]);

        let mut windows = Collector::new(false, true, KeyStyle::Words { logo: "Win" }, us);
        press(
            &mut windows,
            &[Key::MetaRight, Key::ShiftLeft, Key::KeyS],
            false,
        );
        assert_eq!(labels(&mut windows), ["Shift Win S"]);
    }

    #[test]
    fn keys_are_named_as_the_keyboard_layout_has_them() {
        let french: Lookup = |key| {
            Some(match key {
                Key::KeyW => Legend::Character('z'),
                Key::SemiColon => Legend::Character('m'),
                Key::Num2 => return None,
                Key::Quote => Legend::Character('ù'),
                Key::BackSlash => Legend::Character('ß'),
                Key::KeyQ => Legend::Character('й'),
                Key::AltGr => Legend::AltGr,
                _ => return None,
            })
        };
        let mut collector = Collector::new(false, true, WORDS, french);
        press(&mut collector, &[Key::ControlLeft, Key::KeyW], false);
        for key in [
            Key::SemiColon,
            Key::Num2,
            Key::Quote,
            Key::BackSlash,
            Key::KeyQ,
        ] {
            press(&mut collector, &[key], false);
        }
        press(&mut collector, &[Key::AltGr, Key::Num2], false);
        assert_eq!(
            labels(&mut collector),
            ["Ctrl Z", "M", "2", "Ù", "ß", "Q", "AltGr 2"]
        );
    }

    #[test]
    fn the_control_windows_sends_with_alt_gr_is_not_shown() {
        let mut collector = Collector::new(false, true, KeyStyle::Words { logo: "Win" }, us);
        let start = Instant::now();
        let alt_gr = [Key::ControlLeft, Key::AltGr, Key::KeyQ];
        for key in alt_gr {
            collector.add(&EventType::KeyPress(key), start, false);
        }
        for key in alt_gr {
            collector.add(&EventType::KeyRelease(key), start, false);
        }
        for (key, after) in [(Key::ControlLeft, 0), (Key::AltGr, 200), (Key::KeyQ, 300)] {
            let at = start + Duration::from_millis(1000 + after);
            collector.add(&EventType::KeyPress(key), at, false);
        }
        assert_eq!(labels(&mut collector), ["AltGr Q", "Ctrl Alt Q"]);

        let mut collector = Collector::new(false, true, KeyStyle::WINDOWS, us);
        let mut press = |key, after| {
            let at = start + Duration::from_millis(after);
            collector.add(&EventType::KeyPress(key), at, false);
        };
        press(Key::ControlLeft, 0);
        press(Key::ControlLeft, 500);
        press(Key::ControlLeft, 530);
        press(Key::AltGr, 535);
        press(Key::KeyQ, 700);
        assert_eq!(labels(&mut collector), ["Ctrl Alt Q"], "Ctrl was repeating");

        let mut collector = Collector::new(false, true, KeyStyle::WINDOWS, us);
        let mut press = |key, after| {
            let at = start + Duration::from_millis(after);
            collector.add(&EventType::KeyPress(key), at, false);
        };
        press(Key::ControlLeft, 0);
        press(Key::AltGr, 0);
        press(Key::AltGr, 500);
        press(Key::ControlLeft, 530);
        press(Key::AltGr, 530);
        press(Key::KeyQ, 700);
        assert_eq!(labels(&mut collector), ["AltGr Q"], "AltGr was repeating");
    }

    #[test]
    fn every_modifier_has_its_place() {
        let all = [
            Key::ShiftLeft,
            Key::Alt,
            Key::ControlRight,
            Key::MetaLeft,
            Key::Return,
        ];
        let mut mac = Collector::new(false, true, KeyStyle::Mac, us);
        press(&mut mac, &all, false);
        assert_eq!(labels(&mut mac), ["⌘ ⌃ ⌥ ⇧ ↩"]);
        let mut words = Collector::new(false, true, WORDS, us);
        press(&mut words, &all, false);
        assert_eq!(labels(&mut words), ["Ctrl Alt Shift Super Enter"]);
    }

    #[test]
    fn special_keys_have_names_and_media_keys_none() {
        assert_eq!(KeyStyle::Mac.key_name(Key::Backspace), Some("⌫"));
        assert_eq!(WORDS.key_name(Key::Backspace), Some("Backspace"));
        assert_eq!(KeyStyle::Mac.key_name(Key::Escape), Some("esc"));
        assert_eq!(WORDS.key_name(Key::PageDown), Some("Page Down"));
        assert_eq!(KeyStyle::Mac.key_name(Key::LeftArrow), Some("←"));
        assert_eq!(WORDS.key_name(Key::LeftArrow), Some("Left"));
        assert_eq!(WORDS.key_name(Key::Kp7), Some("7"));
        assert_eq!(WORDS.key_name(Key::F13), Some("F13"));
        assert_eq!(WORDS.key_name(Key::VolumeUp), None);
        assert_eq!(WORDS.key_name(Key::Unknown(999)), None);
        assert_eq!(WORDS.key_name(Key::ShiftLeft), None);
    }

    #[test]
    fn a_modifier_alone_shows_nothing_and_released_ones_drop_out() {
        let mut collector = Collector::new(false, true, WORDS, us);
        press(&mut collector, &[Key::ControlLeft], false);
        assert!(labels(&mut collector).is_empty());
        press(&mut collector, &[Key::ControlLeft, Key::KeyC], false);
        press(&mut collector, &[Key::KeyC], false);
        assert_eq!(labels(&mut collector), ["Ctrl C", "C"]);
        let at = Instant::now();
        collector.add(&EventType::KeyPress(Key::ShiftLeft), at, false);
        collector.add(&EventType::KeyPress(Key::ShiftRight), at, false);
        collector.add(&EventType::KeyRelease(Key::ShiftLeft), at, false);
        collector.add(&EventType::KeyPress(Key::KeyA), at, false);
        assert_eq!(labels(&mut collector), ["Shift A"]);
    }

    #[test]
    fn keys_typed_under_secure_input_are_left_out() {
        let mut collector = Collector::new(true, true, KeyStyle::Mac, us);
        press(&mut collector, &[Key::KeyH, Key::KeyI], false);
        let at = Instant::now();
        collector.add(&EventType::KeyPress(Key::ShiftLeft), at, true);
        collector.add(&EventType::KeyPress(Key::KeyP), at, true);
        collector.add(&EventType::KeyRelease(Key::KeyP), at, true);
        collector.add(&EventType::ButtonPress(Button::Left), at, true);
        collector.add(&EventType::KeyPress(Key::KeyW), at, false);
        let events = collector.take();
        let kinds: Vec<_> = events.into_iter().map(|event| event.kind).collect();
        assert_eq!(
            kinds,
            [
                InputKind::Typed {
                    character: 'H',
                    label: "H".into(),
                },
                InputKind::Typed {
                    character: 'I',
                    label: "I".into(),
                },
                InputKind::Click,
                InputKind::Typed {
                    character: 'W',
                    label: "⇧ W".into(),
                },
            ]
        );
    }

    #[test]
    fn only_plain_typing_can_be_joined_into_words() {
        let mut collector = Collector::new(false, true, KeyStyle::Mac, us);
        for keys in [
            &[Key::KeyH][..],
            &[Key::ShiftLeft, Key::KeyI],
            &[Key::Space],
            &[Key::Num4],
            &[Key::ShiftLeft, Key::Num4],
            &[Key::ControlLeft, Key::KeyC],
            &[Key::MetaLeft, Key::KeyV],
            &[Key::Return],
            &[Key::LeftArrow],
            &[Key::F5],
        ] {
            press(&mut collector, keys, false);
        }
        let typed: Vec<_> = collector
            .take()
            .into_iter()
            .map(|event| match event.kind {
                InputKind::Typed { character, .. } => Some(character),
                _ => None,
            })
            .collect();
        assert_eq!(typed[..4], [Some('H'), Some('I'), Some(' '), Some('4')]);
        assert_eq!(typed[4..], [None; 6]);
    }

    #[test]
    fn only_what_was_asked_for_is_collected() {
        let at = Instant::now();
        let mut clicks = Collector::new(true, false, WORDS, us);
        clicks.add(&EventType::KeyPress(Key::KeyA), at, false);
        clicks.add(&EventType::ButtonPress(Button::Right), at, false);
        clicks.add(&EventType::ButtonRelease(Button::Right), at, false);
        clicks.add(&EventType::ButtonPress(Button::Unknown(8)), at, false);
        clicks.add(&EventType::MouseMove { x: 1.0, y: 2.0 }, at, false);
        clicks.add(
            &EventType::Wheel {
                delta_x: 0,
                delta_y: 1,
            },
            at,
            false,
        );
        assert_eq!(
            clicks.take(),
            [InputEvent {
                at,
                kind: InputKind::Click,
                position: None,
            }]
        );
        assert!(clicks.take().is_empty());

        let mut keys = Collector::new(false, true, WORDS, us);
        keys.add(&EventType::ButtonPress(Button::Left), at, false);
        keys.add(&EventType::KeyPress(Key::KeyA), at, false);
        assert_eq!(labels(&mut keys), ["A"]);
    }

    #[test]
    fn a_click_is_placed_where_the_pointer_last_moved() {
        let at = Instant::now();
        let mut clicks = Collector::new(true, false, WORDS, us);
        clicks.add(&EventType::ButtonPress(Button::Left), at, false);
        clicks.add(&EventType::MouseMove { x: 10.0, y: 20.0 }, at, false);
        clicks.add(&EventType::MouseMove { x: 15.5, y: 30.0 }, at, false);
        clicks.add(&EventType::ButtonPress(Button::Left), at, false);
        let positions: Vec<_> = clicks.take().into_iter().map(|e| e.position).collect();
        assert_eq!(positions, [None, Some((15.5, 30.0))]);
        let mut keys = Collector::new(false, true, WORDS, us);
        keys.add(&EventType::MouseMove { x: 1.0, y: 1.0 }, at, false);
        assert_eq!(keys.pointer, Some((1.0, 1.0)));
    }

    #[test]
    fn this_platform_has_a_style() {
        let style = KeyStyle::current();
        if cfg!(target_os = "macos") {
            assert_eq!(style, KeyStyle::Mac);
        } else {
            assert!(matches!(style, KeyStyle::Words { .. }));
            assert!(!secure_input());
        }
    }
}
