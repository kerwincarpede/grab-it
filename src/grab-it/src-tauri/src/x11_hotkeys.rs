use std::{
    collections::HashMap,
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
    keycode: Keycode,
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

    fn keycode(&self, keysym: u32) -> Result<Option<Keycode>, String> {
        let setup = self.conn.setup();
        let first = setup.min_keycode;
        let count = setup.max_keycode - first + 1;
        let mapping = self
            .conn
            .get_keyboard_mapping(first, count)
            .map_err(|err| err.to_string())?
            .reply()
            .map_err(|err| err.to_string())?;
        let per_key = usize::from(mapping.keysyms_per_keycode).max(1);
        Ok(mapping
            .keysyms
            .chunks(per_key)
            .position(|keysyms| keysyms.contains(&keysym))
            .and_then(|at| u8::try_from(at).ok())
            .map(|at| first + at))
    }

    fn pressed(&self, keycode: Keycode, state: KeyButMask) -> Option<Shortcut> {
        let mods = shortcut_mods(state);
        self.grabs()
            .values_mut()
            .find(|grab| grab.keycode == keycode && grab.mods == mods && !grab.down)
            .map(|grab| {
                grab.down = true;
                grab.shortcut
            })
    }

    fn released(&self, keycode: Keycode) {
        for grab in self.grabs().values_mut() {
            if grab.keycode == keycode {
                grab.down = false;
            }
        }
    }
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

impl Grabs {
    pub fn start(on_press: impl Fn(Shortcut) + Send + 'static) -> Result<Self, String> {
        let (conn, screen) = x11rb::connect(None).map_err(|err| err.to_string())?;
        let root = conn.setup().roots[screen].root;
        if report_held_keys_once(&conn).is_none() {
            eprintln!("Grab-it: this X server repeats a held hotkey");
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
        let keycode = keysym(shortcut.key)
            .map(|keysym| shared.keycode(keysym))
            .transpose()?
            .flatten()
            .ok_or("this keyboard has no such key")?;
        let mods = mods_of(shortcut.mods);
        for variant in locked_variants(mods) {
            let grabbed = shared
                .conn
                .grab_key(
                    false,
                    shared.root,
                    variant,
                    keycode,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )
                .map_err(|err| err.to_string())?
                .check();
            if let Err(err) = grabbed {
                shared.ungrab(keycode, mods);
                shared.sync();
                return Err(match err {
                    ReplyError::X11Error(err) if err.error_kind == ErrorKind::Access => {
                        "another app already uses it".into()
                    }
                    err => err.to_string(),
                });
            }
        }
        shared.grabs().insert(
            shortcut.id(),
            Grab {
                shortcut,
                keycode,
                mods,
                down: false,
            },
        );
        Ok(())
    }

    pub fn release(&self, shortcut: Shortcut) {
        let grab = self.0.grabs().remove(&shortcut.id());
        if let Some(grab) = grab {
            self.0.ungrab(grab.keycode, grab.mods);
            self.0.sync();
        }
    }

    pub fn release_all(&self) {
        let grabs = std::mem::take(&mut *self.0.grabs());
        for grab in grabs.values() {
            self.0.ungrab(grab.keycode, grab.mods);
        }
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
}
