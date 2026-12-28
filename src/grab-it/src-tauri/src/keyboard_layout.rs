use rdev::Key;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legend {
    Character(char),
    AltGr,
}

pub type Lookup = fn(Key) -> Option<Legend>;

#[cfg(target_os = "linux")]
pub use linux::legend;
#[cfg(target_os = "macos")]
pub use mac::{legend, refresh};
#[cfg(target_os = "windows")]
pub use windows::legend;

#[cfg(not(target_os = "macos"))]
pub fn refresh() {}

#[cfg(not(target_os = "windows"))]
fn code(key: Key) -> Option<u8> {
    let (x11, mac) = match key {
        Key::BackQuote => (49, 50),
        Key::Minus => (20, 27),
        Key::Equal => (21, 24),
        Key::KeyQ => (24, 12),
        Key::KeyW => (25, 13),
        Key::KeyE => (26, 14),
        Key::KeyR => (27, 15),
        Key::KeyT => (28, 17),
        Key::KeyY => (29, 16),
        Key::KeyU => (30, 32),
        Key::KeyI => (31, 34),
        Key::KeyO => (32, 31),
        Key::KeyP => (33, 35),
        Key::LeftBracket => (34, 33),
        Key::RightBracket => (35, 30),
        Key::KeyA => (38, 0),
        Key::KeyS => (39, 1),
        Key::KeyD => (40, 2),
        Key::KeyF => (41, 3),
        Key::KeyG => (42, 5),
        Key::KeyH => (43, 4),
        Key::KeyJ => (44, 38),
        Key::KeyK => (45, 40),
        Key::KeyL => (46, 37),
        Key::SemiColon => (47, 41),
        Key::Quote => (48, 39),
        Key::BackSlash => (51, 42),
        Key::IntlBackslash => (94, 10),
        Key::KeyZ => (52, 6),
        Key::KeyX => (53, 7),
        Key::KeyC => (54, 8),
        Key::KeyV => (55, 9),
        Key::KeyB => (56, 11),
        Key::KeyN => (57, 45),
        Key::KeyM => (58, 46),
        Key::Comma => (59, 43),
        Key::Dot => (60, 47),
        Key::Slash => (61, 44),
        _ => return None,
    };
    Some(if cfg!(target_os = "macos") { mac } else { x11 })
}

#[cfg(target_os = "linux")]
mod linux {
    use std::cell::RefCell;

    use rdev::Key;
    use x11rb::{
        protocol::xkb::{ConnectionExt as _, ID, MapPart, VMod},
        rust_connection::RustConnection,
    };

    use super::{Legend, code};

    const ALT_GR_CODE: u8 = 108;
    const LEVEL_3_SHIFT: u32 = 0xfe03;

    thread_local! {
        static CONNECTION: RefCell<Option<RustConnection>> = const { RefCell::new(None) };
    }

    pub fn legend(key: Key) -> Option<Legend> {
        let code = if key == Key::AltGr {
            ALT_GR_CODE
        } else {
            code(key)?
        };
        CONNECTION.with_borrow_mut(|kept| {
            if kept.is_none() {
                *kept = connect();
            }
            let symbol = symbol(kept.as_ref()?, code);
            if symbol.is_none() {
                *kept = None;
            }
            named(symbol?)
        })
    }

    fn connect() -> Option<RustConnection> {
        let (conn, _) = x11rb::connect(None).ok()?;
        conn.xkb_use_extension(1, 0).ok()?.reply().ok()?;
        Some(conn)
    }

    fn symbol(conn: &RustConnection, code: u8) -> Option<u32> {
        let keyboard = ID::USE_CORE_KBD.into();
        let state = conn.xkb_get_state(keyboard).ok()?;
        let none = MapPart::default();
        let map = conn
            .xkb_get_map(
                keyboard,
                none,
                MapPart::KEY_SYMS,
                0,
                0,
                code,
                1,
                0,
                0,
                0,
                0,
                VMod::default(),
                0,
                0,
                0,
                0,
                0,
                0,
            )
            .ok()?;
        let group = u8::from(state.reply().ok()?.group);
        let keys = map.reply().ok()?.map.syms_rtrn?;
        let key = keys.first()?;
        Some(plain_symbol(&key.syms, key.group_info, key.width, group))
    }

    fn plain_symbol(symbols: &[u32], group_info: u8, width: u8, group: u8) -> u32 {
        let groups = (group_info & 0x0f).max(1);
        let at = usize::from(group % groups) * usize::from(width);
        symbols.get(at).copied().unwrap_or(0)
    }

    fn named(symbol: u32) -> Option<Legend> {
        if symbol == LEVEL_3_SHIFT {
            return Some(Legend::AltGr);
        }
        let dead = match symbol {
            0xfe50 => '`',
            0xfe51 => '´',
            0xfe52 => '^',
            0xfe53 => '~',
            0xfe54 => '¯',
            0xfe55 => '˘',
            0xfe56 => '˙',
            0xfe57 => '¨',
            0xfe58 => '°',
            0xfe59 => '˝',
            0xfe5a => 'ˇ',
            0xfe5b => '¸',
            0xfe5c => '˛',
            _ => {
                return gtk::gdk::keys::Key::from(symbol)
                    .to_unicode()
                    .map(Legend::Character);
            }
        };
        Some(Legend::Character(dead))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_symbol_comes_from_the_layout_in_use_without_modifiers() {
            let symbols = [0x71, 0x51, 0x40, 0, 0x61, 0x41, 0xe6, 0];
            assert_eq!(plain_symbol(&symbols, 2, 4, 0), 0x71);
            assert_eq!(plain_symbol(&symbols, 2, 4, 1), 0x61);
            assert_eq!(plain_symbol(&symbols, 2, 4, 2), 0x71);
            assert_eq!(plain_symbol(&[], 0, 0, 1), 0);
        }

        #[test]
        fn symbols_are_named_by_their_character() {
            assert_eq!(named(0x7a), Some(Legend::Character('z')));
            assert_eq!(named(0x1e8), Some(Legend::Character('č')));
            assert_eq!(named(0xfe52), Some(Legend::Character('^')));
            assert_eq!(named(0xfe03), Some(Legend::AltGr));
            assert_eq!(named(0xffea), None);
            assert_eq!(named(0), None);
        }

        #[test]
        #[ignore = "needs an X server whose keyboard layout it may change"]
        fn live_x11_key_names_follow_the_layout() {
            let set = |layout: &[&str]| {
                let status = std::process::Command::new("setxkbmap")
                    .args(layout)
                    .status()
                    .unwrap();
                assert!(status.success());
            };
            let character = |c| Some(Legend::Character(c));
            set(&["us"]);
            assert_eq!(legend(Key::KeyW), character('w'));
            assert_eq!(legend(Key::AltGr), None);
            set(&["fr"]);
            assert_eq!(legend(Key::KeyW), character('z'));
            assert_eq!(legend(Key::LeftBracket), character('^'));
            assert_eq!(legend(Key::AltGr), Some(Legend::AltGr));
            set(&["de"]);
            assert_eq!(legend(Key::KeyY), character('z'));
            assert_eq!(legend(Key::SemiColon), character('ö'));
            assert_eq!(legend(Key::Num2), None);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::{ffi::c_void, ptr::NonNull, sync::Mutex};

    use dispatch2::DispatchQueue;
    use objc2_core_foundation::{CFData, CFRetained, CFString, CFType};
    use rdev::Key;

    use super::{Legend, code};

    const DISPLAY: u16 = 3;
    const NO_DEAD_KEYS: u32 = 1;
    const ISO_KEY: u32 = 10;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
        fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut CFType;
        fn TISGetInputSourceProperty(source: &CFType, key: &CFString) -> *const CFData;
        fn LMGetKbdType() -> u8;
        fn UCKeyTranslate(
            layout: *const c_void,
            code: u16,
            action: u16,
            modifiers: u32,
            keyboard: u32,
            options: u32,
            dead_keys: *mut u32,
            room: usize,
            length: *mut usize,
            text: *mut u16,
        ) -> i32;
    }

    static LAYOUT: Mutex<Option<Vec<u8>>> = Mutex::new(None);

    pub fn refresh() {
        DispatchQueue::main().exec_async(|| {
            let layout = read();
            *LAYOUT
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = layout;
        });
    }

    fn read() -> Option<Vec<u8>> {
        unsafe {
            let source = NonNull::new(TISCopyCurrentKeyboardLayoutInputSource())?;
            let source = CFRetained::from_raw(source);
            TISGetInputSourceProperty(&source, kTISPropertyUnicodeKeyLayoutData)
                .as_ref()
                .map(CFData::to_vec)
        }
    }

    pub fn legend(key: Key) -> Option<Legend> {
        let key = match key {
            Key::Unknown(ISO_KEY) => Key::IntlBackslash,
            key => key,
        };
        let code = u16::from(code(key)?);
        let layout = LAYOUT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let layout = layout.as_ref()?;
        let (mut dead_keys, mut length, mut text) = (0, 0, [0u16; 4]);
        let status = unsafe {
            UCKeyTranslate(
                layout.as_ptr().cast(),
                code,
                DISPLAY,
                0,
                u32::from(LMGetKbdType()),
                NO_DEAD_KEYS,
                &mut dead_keys,
                text.len(),
                &mut length,
                text.as_mut_ptr(),
            )
        };
        let text = String::from_utf16(text.get(..length)?).ok()?;
        let mut characters = text.chars();
        match (status, characters.next(), characters.next()) {
            (0, Some(character), None) => Some(Legend::Character(character)),
            _ => None,
        }
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use rdev::Key;
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::{GetKeyboardLayout, MAPVK_VK_TO_CHAR, MapVirtualKeyExW},
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    };

    use super::Legend;

    const CHARACTER: u32 = 0xffff;

    pub fn legend(key: Key) -> Option<Legend> {
        let code = match key {
            Key::SemiColon => 0xba,
            Key::Equal => 0xbb,
            Key::Comma => 0xbc,
            Key::Minus => 0xbd,
            Key::Dot => 0xbe,
            Key::Slash => 0xbf,
            Key::BackQuote => 0xc0,
            Key::LeftBracket => 0xdb,
            Key::BackSlash => 0xdc,
            Key::RightBracket => 0xdd,
            Key::Quote => 0xde,
            Key::Unknown(code @ 0xdf) => code,
            Key::IntlBackslash => 0xe2,
            _ => return None,
        };
        let character = unsafe {
            let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            MapVirtualKeyExW(code, MAPVK_VK_TO_CHAR, Some(GetKeyboardLayout(thread)))
        };
        char::from_u32(character & CHARACTER)
            .filter(|character| *character != '\0')
            .map(Legend::Character)
    }
}
