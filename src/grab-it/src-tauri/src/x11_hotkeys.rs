use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, MutexGuard},
};

use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};
use x11rb::{
    connection::Connection as _,
    errors::ReplyError,
    protocol::{
        ErrorKind, Event, xkb,
        xproto::{ConnectionExt as _, GrabMode, KeyButMask, Keycode, ModMask, Window},
    },
    rust_connection::RustConnection,
};
use xkeysym::key;

struct Grab {
    shortcut: Shortcut,
    keys: Vec<Keycode>,
    mods: ModMask,
    down: bool,
}

struct Shared {
    conn: RustConnection,
    root: Window,
    grabs: Mutex<HashMap<u32, Grab>>,
}

pub struct Grabs(Arc<Shared>);

const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, 1 << 1 | 1 << 4];

fn locked_variants(mods: ModMask) -> [ModMask; 4] {
    LOCKS.map(|locks| mods | ModMask::from(locks))
}

impl Shared {
    fn grabs(&self) -> MutexGuard<'_, HashMap<u32, Grab>> {
        self.grabs.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn ungrab(&self, keycode: Keycode, mods: ModMask) {
        for mods in locked_variants(mods) {
            if let Ok(cookie) = self.conn.ungrab_key(keycode, self.root, mods) {
                cookie.ignore_error();
            }
        }
    }

    fn sync(&self) {
        if let Ok(cookie) = self.conn.get_input_focus() {
            let _ = cookie.reply();
        }
    }

    fn keys(&self, code: Code) -> Result<Vec<Keycode>, String> {
        let (layouts, active) = match self.layouts() {
            Some(layouts) => layouts,
            None => (self.core_mapping()?, 0),
        };
        Ok(keys_for(code, &layouts, active))
    }

    fn layouts(&self) -> Option<(Vec<Key>, usize)> {
        let keyboard = xkb::ID::USE_CORE_KBD.into();
        let none = xkb::MapPart::default();
        let state = xkb::ConnectionExt::xkb_get_state(&self.conn, keyboard).ok()?;
        let map = xkb::ConnectionExt::xkb_get_map(
            &self.conn,
            keyboard,
            xkb::MapPart::KEY_SYMS,
            none,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
            xkb::VMod::default(),
            0,
            0,
            0,
            0,
            0,
            0,
        )
        .ok()?
        .reply()
        .ok()?;
        let keys = (map.first_key_sym..=Keycode::MAX)
            .zip(map.map.syms_rtrn?)
            .map(|(code, key)| Key {
                code,
                layouts: key
                    .syms
                    .chunks(usize::from(key.width).max(1))
                    .map(<[u32]>::to_vec)
                    .collect(),
            })
            .collect();
        Some((keys, usize::from(u8::from(state.reply().ok()?.group))))
    }

    fn core_mapping(&self) -> Result<Vec<Key>, String> {
        let setup = self.conn.setup();
        let first = setup.min_keycode;
        let mapping = self
            .conn
            .get_keyboard_mapping(first, setup.max_keycode - first + 1)
            .map_err(|err| err.to_string())?
            .reply()
            .map_err(|err| err.to_string())?;
        let per_key = usize::from(mapping.keysyms_per_keycode).max(1);
        Ok((first..=setup.max_keycode)
            .zip(mapping.keysyms.chunks(per_key))
            .map(|(code, keysyms)| Key {
                code,
                layouts: vec![keysyms.to_vec()],
            })
            .collect())
    }

    fn take(&self, keycode: Keycode, mods: ModMask) -> Result<(), String> {
        for variant in locked_variants(mods) {
            let grabbed = self
                .conn
                .grab_key(
                    false,
                    self.root,
                    variant,
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .map_err(|err| err.to_string())?
                .check();
            if let Err(err) = grabbed {
                self.ungrab(keycode, mods);
                self.sync();
                return Err(match err {
                    ReplyError::X11Error(err) if err.error_kind == ErrorKind::Access => {
                        "another app already uses it".into()
                    }
                    err => err.to_string(),
                });
            }
        }
        Ok(())
    }

    fn follow_layout(&self) {
        let mut grabs = self.grabs();
        let before = held(&grabs);
        for grab in grabs.values_mut() {
            match self.keys(grab.shortcut.key) {
                Ok(keys) if !keys.is_empty() => grab.keys = keys,
                Ok(_) => {}
                Err(err) => eprintln!("Grab-it: could not read the keyboard layout: {err}"),
            }
        }
        let after = held(&grabs);
        for &(keycode, mods) in before.difference(&after) {
            self.ungrab(keycode, mods.into());
        }
        for &(keycode, mods) in after.difference(&before) {
            if let Err(err) = self.take(keycode, mods.into()) {
                eprintln!("Grab-it: could not hold a hotkey in this keyboard layout: {err}");
            }
        }
        self.sync();
    }

    fn pressed(&self, keycode: Keycode, state: KeyButMask) -> Option<Shortcut> {
        let mods = shortcut_mods(state);
        let mut grabs = self.grabs();
        grabs
            .values_mut()
            .filter(|grab| grab.mods == mods)
            .filter_map(|grab| {
                let at = grab.keys.iter().position(|key| *key == keycode)?;
                Some((at, grab))
            })
            .min_by_key(|(at, _)| *at)
            .filter(|(_, grab)| !grab.down)
            .map(|(_, grab)| {
                grab.down = true;
                grab.shortcut
            })
    }

    fn released(&self, keycode: Keycode) {
        for grab in self.grabs().values_mut() {
            if grab.keys.contains(&keycode) {
                grab.down = false;
            }
        }
    }
}

struct Key {
    code: Keycode,
    layouts: Vec<Vec<u32>>,
}

fn keys_for(code: Code, keyboard: &[Key], active: usize) -> Vec<Keycode> {
    let Some(symbol) = keysym(code) else {
        return Vec::new();
    };
    let plain = if (key::A..=key::Z).contains(&symbol) {
        symbol + (key::a - key::A)
    } else {
        symbol
    };
    let typed_now = keyboard.iter().find(|key| {
        let layouts = key.layouts.len().max(1);
        key.layouts
            .get(active % layouts)
            .and_then(|symbols| symbols.first())
            .is_some_and(|first| *first == plain || *first == symbol)
    });
    let typed_anywhere = keyboard
        .iter()
        .find(|key| key.layouts.iter().flatten().any(|each| *each == symbol));
    let mut keys: Vec<Keycode> = typed_now
        .into_iter()
        .chain(typed_anywhere)
        .map(|key| key.code)
        .collect();
    keys.dedup();
    if keys.is_empty() {
        keys.extend(position_of(code));
    }
    keys
}

fn position_of(code: Code) -> Option<Keycode> {
    Some(match code {
        Code::KeyQ => 24,
        Code::KeyW => 25,
        Code::KeyE => 26,
        Code::KeyR => 27,
        Code::KeyT => 28,
        Code::KeyY => 29,
        Code::KeyU => 30,
        Code::KeyI => 31,
        Code::KeyO => 32,
        Code::KeyP => 33,
        Code::KeyA => 38,
        Code::KeyS => 39,
        Code::KeyD => 40,
        Code::KeyF => 41,
        Code::KeyG => 42,
        Code::KeyH => 43,
        Code::KeyJ => 44,
        Code::KeyK => 45,
        Code::KeyL => 46,
        Code::KeyZ => 52,
        Code::KeyX => 53,
        Code::KeyC => 54,
        Code::KeyV => 55,
        Code::KeyB => 56,
        Code::KeyN => 57,
        Code::KeyM => 58,
        Code::F13 => 191,
        Code::F14 => 192,
        Code::F15 => 193,
        Code::F16 => 194,
        Code::F17 => 195,
        Code::F18 => 196,
        Code::F19 => 197,
        Code::F20 => 198,
        Code::F21 => 199,
        Code::F22 => 200,
        Code::F23 => 201,
        Code::F24 => 202,
        _ => return None,
    })
}

fn held(grabs: &HashMap<u32, Grab>) -> BTreeSet<(Keycode, u16)> {
    grabs
        .values()
        .flat_map(|grab| {
            let mods = u16::from(grab.mods);
            grab.keys.iter().map(move |key| (*key, mods))
        })
        .collect()
}

fn shortcut_mods(state: KeyButMask) -> ModMask {
    let held =
        state & (KeyButMask::CONTROL | KeyButMask::SHIFT | KeyButMask::MOD1 | KeyButMask::MOD4);
    ModMask::from(held.bits())
}

fn mods_of(modifiers: Modifiers) -> ModMask {
    let mut mods = ModMask::default();
    if modifiers.contains(Modifiers::SHIFT) {
        mods |= ModMask::SHIFT;
    }
    if modifiers.contains(Modifiers::CONTROL) {
        mods |= ModMask::CONTROL;
    }
    if modifiers.contains(Modifiers::ALT) {
        mods |= ModMask::M1;
    }
    if modifiers.intersects(Modifiers::SUPER | Modifiers::META) {
        mods |= ModMask::M4;
    }
    mods
}

fn report_held_keys_once(conn: &RustConnection) -> Option<()> {
    xkb::ConnectionExt::xkb_use_extension(conn, 1, 0)
        .ok()?
        .reply()
        .ok()?;
    xkb::ConnectionExt::xkb_per_client_flags(
        conn,
        xkb::ID::USE_CORE_KBD.into(),
        xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT,
        xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT,
        Default::default(),
        Default::default(),
        Default::default(),
    )
    .ok()?
    .reply()
    .ok()?;
    Some(())
}

fn watch_layout(conn: &RustConnection) -> Option<()> {
    xkb::ConnectionExt::xkb_select_events(
        conn,
        xkb::ID::USE_CORE_KBD.into(),
        xkb::EventType::default(),
        xkb::EventType::NEW_KEYBOARD_NOTIFY | xkb::EventType::MAP_NOTIFY,
        xkb::MapPart::KEY_SYMS,
        xkb::MapPart::KEY_SYMS,
        &xkb::SelectEventsAux::new().state_notify(xkb::SelectEventsAuxStateNotify {
            affect_state: xkb::StatePart::GROUP_STATE,
            state_details: xkb::StatePart::GROUP_STATE,
        }),
    )
    .ok()?
    .check()
    .ok()
}

impl Grabs {
    pub fn start(on_press: impl Fn(Shortcut) + Send + 'static) -> Result<Self, String> {
        let (conn, screen) = x11rb::connect(None).map_err(|err| err.to_string())?;
        let root = conn.setup().roots[screen].root;
        if report_held_keys_once(&conn).is_none() {
            eprintln!("Grab-it: this X server repeats a held hotkey");
        }
        if watch_layout(&conn).is_none() {
            eprintln!("Grab-it: hotkeys will not follow a change of keyboard layout");
        }
        let shared = Arc::new(Shared {
            conn,
            root,
            grabs: Mutex::default(),
        });
        let listening = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("grab-it-hotkeys".into())
            .spawn(move || {
                while let Ok(event) = listening.conn.wait_for_event() {
                    match event {
                        Event::KeyPress(event) => {
                            if let Some(shortcut) = listening.pressed(event.detail, event.state) {
                                on_press(shortcut);
                            }
                        }
                        Event::KeyRelease(event) => listening.released(event.detail),
                        Event::XkbStateNotify(_)
                        | Event::XkbMapNotify(_)
                        | Event::XkbNewKeyboardNotify(_)
                        | Event::MappingNotify(_) => listening.follow_layout(),
                        _ => {}
                    }
                }
            })
            .map_err(|err| err.to_string())?;
        Ok(Self(shared))
    }

    pub fn grab(&self, shortcut: Shortcut) -> Result<(), String> {
        if self.holds(shortcut) {
            return Ok(());
        }
        let shared = &self.0;
        let mut grabs = shared.grabs();
        let keys = shared.keys(shortcut.key)?;
        let (first, others) = keys.split_first().ok_or(crate::hotkeys::NO_SUCH_KEY)?;
        let mods = mods_of(shortcut.mods);
        shared.take(*first, mods)?;
        let others = others
            .iter()
            .copied()
            .filter(|key| shared.take(*key, mods).is_ok());
        let keys = std::iter::once(*first).chain(others).collect();
        grabs.insert(
            shortcut.id(),
            Grab {
                shortcut,
                keys,
                mods,
                down: false,
            },
        );
        Ok(())
    }

    pub fn release(&self, shortcut: Shortcut) {
        let mut grabs = self.0.grabs();
        let before = held(&grabs);
        if grabs.remove(&shortcut.id()).is_some() {
            for &(keycode, mods) in before.difference(&held(&grabs)) {
                self.0.ungrab(keycode, mods.into());
            }
            self.0.sync();
        }
    }

    pub fn release_all(&self) {
        let mut grabs = self.0.grabs();
        for (keycode, mods) in held(&grabs) {
            self.0.ungrab(keycode, mods.into());
        }
        grabs.clear();
        self.0.sync();
    }

    pub fn holds(&self, shortcut: Shortcut) -> bool {
        self.0.grabs().contains_key(&shortcut.id())
    }
}

fn keysym(code: Code) -> Option<u32> {
    Some(match code {
        Code::KeyA => key::A,
        Code::KeyB => key::B,
        Code::KeyC => key::C,
        Code::KeyD => key::D,
        Code::KeyE => key::E,
        Code::KeyF => key::F,
        Code::KeyG => key::G,
        Code::KeyH => key::H,
        Code::KeyI => key::I,
        Code::KeyJ => key::J,
        Code::KeyK => key::K,
        Code::KeyL => key::L,
        Code::KeyM => key::M,
        Code::KeyN => key::N,
        Code::KeyO => key::O,
        Code::KeyP => key::P,
        Code::KeyQ => key::Q,
        Code::KeyR => key::R,
        Code::KeyS => key::S,
        Code::KeyT => key::T,
        Code::KeyU => key::U,
        Code::KeyV => key::V,
        Code::KeyW => key::W,
        Code::KeyX => key::X,
        Code::KeyY => key::Y,
        Code::KeyZ => key::Z,
        Code::Digit0 => key::_0,
        Code::Digit1 => key::_1,
        Code::Digit2 => key::_2,
        Code::Digit3 => key::_3,
        Code::Digit4 => key::_4,
        Code::Digit5 => key::_5,
        Code::Digit6 => key::_6,
        Code::Digit7 => key::_7,
        Code::Digit8 => key::_8,
        Code::Digit9 => key::_9,
        Code::Backslash => key::backslash,
        Code::BracketLeft => key::bracketleft,
        Code::BracketRight => key::bracketright,
        Code::Backquote => key::grave,
        Code::Comma => key::comma,
        Code::Equal => key::equal,
        Code::Minus => key::minus,
        Code::Period => key::period,
        Code::Quote => key::apostrophe,
        Code::Semicolon => key::semicolon,
        Code::Slash => key::slash,
        Code::Backspace => key::BackSpace,
        Code::CapsLock => key::Caps_Lock,
        Code::Enter => key::Return,
        Code::NumpadEnter => key::KP_Enter,
        Code::Space => key::space,
        Code::Tab => key::Tab,
        Code::Delete => key::Delete,
        Code::End => key::End,
        Code::Home => key::Home,
        Code::Insert => key::Insert,
        Code::PageDown => key::Page_Down,
        Code::PageUp => key::Page_Up,
        Code::ArrowDown => key::Down,
        Code::ArrowLeft => key::Left,
        Code::ArrowRight => key::Right,
        Code::ArrowUp => key::Up,
        Code::Numpad0 => key::KP_0,
        Code::Numpad1 => key::KP_1,
        Code::Numpad2 => key::KP_2,
        Code::Numpad3 => key::KP_3,
        Code::Numpad4 => key::KP_4,
        Code::Numpad5 => key::KP_5,
        Code::Numpad6 => key::KP_6,
        Code::Numpad7 => key::KP_7,
        Code::Numpad8 => key::KP_8,
        Code::Numpad9 => key::KP_9,
        Code::NumpadAdd => key::KP_Add,
        Code::NumpadDecimal => key::KP_Decimal,
        Code::NumpadDivide => key::KP_Divide,
        Code::NumpadMultiply => key::KP_Multiply,
        Code::NumpadSubtract => key::KP_Subtract,
        Code::NumLock => key::Num_Lock,
        Code::Escape => key::Escape,
        Code::PrintScreen => key::Print,
        Code::ScrollLock => key::Scroll_Lock,
        Code::Pause => key::Pause,
        Code::F1 => key::F1,
        Code::F2 => key::F2,
        Code::F3 => key::F3,
        Code::F4 => key::F4,
        Code::F5 => key::F5,
        Code::F6 => key::F6,
        Code::F7 => key::F7,
        Code::F8 => key::F8,
        Code::F9 => key::F9,
        Code::F10 => key::F10,
        Code::F11 => key::F11,
        Code::F12 => key::F12,
        Code::F13 => key::F13,
        Code::F14 => key::F14,
        Code::F15 => key::F15,
        Code::F16 => key::F16,
        Code::F17 => key::F17,
        Code::F18 => key::F18,
        Code::F19 => key::F19,
        Code::F20 => key::F20,
        Code::F21 => key::F21,
        Code::F22 => key::F22,
        Code::F23 => key::F23,
        Code::F24 => key::F24,
        Code::AudioVolumeDown => key::XF86_AudioLowerVolume,
        Code::AudioVolumeMute => key::XF86_AudioMute,
        Code::AudioVolumeUp => key::XF86_AudioRaiseVolume,
        Code::MediaPlay => key::XF86_AudioPlay,
        Code::MediaPause => key::XF86_AudioPause,
        Code::MediaStop => key::XF86_AudioStop,
        Code::MediaTrackNext => key::XF86_AudioNext,
        Code::MediaTrackPrevious => key::XF86_AudioPrev,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use std::{str::FromStr, sync::mpsc, time::Duration};

    use super::*;
    use crate::hotkeys::Hotkeys;

    #[test]
    fn every_default_hotkey_and_scroll_key_has_a_key() {
        let hotkeys = Hotkeys::default();
        let defaults = hotkeys
            .entries()
            .into_iter()
            .filter(|(_, _, accelerator)| !accelerator.is_empty())
            .map(|(_, _, accelerator)| Shortcut::from_str(accelerator).unwrap());
        let scroll =
            [Code::Escape, Code::Enter, Code::NumpadEnter].map(|code| Shortcut::new(None, code));
        for shortcut in defaults.chain(scroll) {
            assert!(keysym(shortcut.key).is_some(), "{shortcut}");
        }
        assert_eq!(keysym(Code::Lang1), None);
    }

    #[test]
    fn caps_and_num_lock_do_not_change_a_shortcut() {
        let mods = mods_of(Modifiers::CONTROL | Modifiers::ALT);
        assert_eq!(mods, ModMask::CONTROL | ModMask::M1);
        assert_eq!(
            shortcut_mods(KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::LOCK),
            mods
        );
        let variants = locked_variants(mods);
        assert!(variants.contains(&(mods | ModMask::LOCK)));
        assert!(variants.contains(&(mods | ModMask::M2 | ModMask::LOCK)));
        assert_eq!(mods_of(Modifiers::SUPER), ModMask::M4);
        assert_eq!(mods_of(Modifiers::SHIFT), ModMask::SHIFT);
    }

    #[test]
    #[ignore = "needs an X11 display"]
    fn live_x11_hotkeys_let_go_of_a_key_at_once() {
        let escape = Shortcut::new(None, Code::Escape);
        let region = Shortcut::from_str("Ctrl+Alt+F9").unwrap();
        let (sent, pressed) = mpsc::channel();
        let ours = Grabs::start(move |shortcut| {
            let _ = sent.send(shortcut);
        })
        .unwrap();
        let other = Grabs::start(|_| {}).unwrap();

        ours.grab(escape).unwrap();
        ours.grab(region).unwrap();
        assert!(ours.holds(escape));
        assert_eq!(
            other.grab(escape),
            Err("another app already uses it".into())
        );
        rdev::simulate(&rdev::EventType::KeyPress(rdev::Key::Escape)).unwrap();
        rdev::simulate(&rdev::EventType::KeyRelease(rdev::Key::Escape)).unwrap();
        assert_eq!(pressed.recv_timeout(Duration::from_secs(5)), Ok(escape));

        let enter = Shortcut::new(None, Code::Enter);
        ours.grab(enter).unwrap();
        ours.grab(Shortcut::new(None, Code::NumpadEnter)).unwrap();
        rdev::simulate(&rdev::EventType::KeyPress(rdev::Key::Return)).unwrap();
        rdev::simulate(&rdev::EventType::KeyRelease(rdev::Key::Return)).unwrap();
        assert_eq!(pressed.recv_timeout(Duration::from_secs(5)), Ok(enter));

        ours.release(escape);
        assert!(!ours.holds(escape));
        other.grab(escape).unwrap();
        other.release_all();

        ours.release_all();
        other.grab(region).unwrap();
        other.release_all();
    }

    fn keyboard(rows: &[(Keycode, &[&str])]) -> Vec<Key> {
        rows.iter()
            .map(|(code, layouts)| Key {
                code: *code,
                layouts: layouts
                    .iter()
                    .map(|symbols| symbols.chars().map(u32::from).collect())
                    .collect(),
            })
            .collect()
    }

    #[test]
    fn a_letter_is_the_key_that_types_it_in_the_layout_in_use() {
        let french = keyboard(&[(24, &["aA"]), (38, &["qQ"])]);
        assert_eq!(keys_for(Code::KeyA, &french, 0), [24]);
        assert_eq!(keys_for(Code::KeyQ, &french, 0), [38]);

        let turkish = keyboard(&[(31, &["\u{131}I"]), (48, &["i\u{130}"])]);
        assert_eq!(keys_for(Code::KeyI, &turkish, 0), [48, 31]);
    }

    #[test]
    fn with_two_layouts_the_key_a_saved_hotkey_had_before_stays_second() {
        let both = keyboard(&[(24, &["qQ", "aA"]), (38, &["aA", "qQ"])]);
        assert_eq!(keys_for(Code::KeyA, &both, 0), [38, 24]);
        assert_eq!(keys_for(Code::KeyA, &both, 1), [24]);
        assert_eq!(keys_for(Code::KeyQ, &both, 0), [24]);
    }

    #[test]
    fn a_letter_no_layout_types_is_found_by_its_position() {
        let russian = keyboard(&[(13, &["4;"]), (38, &["\u{6c6}\u{6e6}"])]);
        assert_eq!(keys_for(Code::KeyA, &russian, 0), [38]);
        assert_eq!(keys_for(Code::Semicolon, &russian, 0), [13]);
        assert_eq!(keys_for(Code::AudioVolumeUp, &russian, 0), [0; 0]);
    }

    #[test]
    fn f13_to_f24_are_found_by_position_where_the_layout_gives_them_other_symbols() {
        let evdev = keyboard(&[(191, &["\u{ff81}"])]);
        assert_eq!(keys_for(Code::F13, &evdev, 0), [191]);
        assert_eq!(keys_for(Code::F24, &evdev, 0), [202]);
    }

    #[test]
    #[ignore = "needs an X server whose keyboard layout it may change"]
    fn live_x11_layout_moves_hotkeys_with_their_letters() {
        let set = |layout: &str| {
            let status = std::process::Command::new("setxkbmap")
                .args(["-layout", layout])
                .status()
                .unwrap();
            assert!(status.success());
        };
        let (sent, pressed) = mpsc::channel();
        let ours = Grabs::start(move |shortcut| {
            let _ = sent.send(shortcut);
        })
        .unwrap();
        let hit = |keycode: u32| {
            for kind in [
                rdev::EventType::KeyPress(rdev::Key::ControlLeft),
                rdev::EventType::KeyPress(rdev::Key::Unknown(keycode)),
                rdev::EventType::KeyRelease(rdev::Key::Unknown(keycode)),
                rdev::EventType::KeyRelease(rdev::Key::ControlLeft),
            ] {
                rdev::simulate(&kind).unwrap();
            }
        };
        let lands = |keycode: u32, shortcut: Shortcut| {
            hit(keycode);
            assert_eq!(
                pressed.recv_timeout(Duration::from_secs(5)),
                Ok(shortcut),
                "key {keycode}"
            );
        };
        let follows = |keycode: u32, shortcut: Shortcut| {
            let followed = (0..50).any(|_| {
                hit(keycode);
                pressed.recv_timeout(Duration::from_millis(100)) == Ok(shortcut)
            });
            assert!(followed, "{shortcut} is not on key {keycode}");
            while pressed.recv_timeout(Duration::from_millis(100)).is_ok() {}
        };
        let a = Shortcut::from_str("Ctrl+A").unwrap();
        let q = Shortcut::from_str("Ctrl+Q").unwrap();

        set("us,fr");
        ours.grab(a).unwrap();
        lands(38, a);
        lands(24, a);
        ours.grab(q).unwrap();
        lands(24, q);
        ours.release(q);
        lands(24, a);

        set("de");
        ours.release_all();
        let z = Shortcut::from_str("Ctrl+Z").unwrap();
        ours.grab(z).unwrap();
        lands(29, z);
        set("us");
        follows(52, z);

        set("us,de");
        let (conn, _) = x11rb::connect(None).unwrap();
        xkb::ConnectionExt::xkb_use_extension(&conn, 1, 0)
            .unwrap()
            .reply()
            .unwrap();
        xkb::ConnectionExt::xkb_latch_lock_state(
            &conn,
            xkb::ID::USE_CORE_KBD.into(),
            ModMask::default(),
            ModMask::default(),
            true,
            xkb::Group::M2,
            ModMask::default(),
            false,
            0,
        )
        .unwrap()
        .check()
        .unwrap();
        follows(29, z);

        let f13 = Shortcut::from_str("Ctrl+F13").unwrap();
        ours.grab(f13).unwrap();
        lands(191, f13);

        set("ru");
        ours.release_all();
        ours.grab(a).unwrap();
        lands(38, a);
        set("us");
    }
}
