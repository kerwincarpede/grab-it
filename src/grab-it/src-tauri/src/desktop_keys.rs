use gtk::{gdk, gio, prelude::*};

use crate::{
    hotkeys::{HotkeyAction, Hotkeys},
    portal::{Desktop, offered_to_desktop, portal_trigger},
};

const GNOME_SCHEMAS: [&str; 5] = [
    "org.gnome.shell.keybindings",
    "org.gnome.desktop.wm.keybindings",
    "org.gnome.mutter.keybindings",
    "org.gnome.mutter.wayland.keybindings",
    "org.gnome.settings-daemon.plugins.media-keys",
];

const MODIFIERS: [(&str, &str); 4] = [
    ("CTRL", "Ctrl"),
    ("ALT", "Alt"),
    ("SHIFT", "Shift"),
    ("LOGO", "Super"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Declined,
    Bound(Vec<(HotkeyAction, String)>),
}

#[derive(Debug, Default, PartialEq)]
pub struct Review {
    pub labels: Vec<(HotkeyAction, String)>,
    pub problems: Vec<String>,
    pub unreadable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keys {
    modifiers: [bool; 4],
    key: gdk::keys::Key,
}

impl Keys {
    fn new(modifiers: [bool; 4], name: &str) -> Option<Self> {
        let name = match name {
            "Sys_Req" => "Print",
            "ScrollLock" => "Scroll_Lock",
            "PgUp" => "Page_Up",
            "PgDown" => "Page_Down",
            "Ins" => "Insert",
            "Del" => "Delete",
            "Esc" => "Escape",
            "Space" => "space",
            "Backspace" => "BackSpace",
            name => name,
        };
        let mut letters = name.chars();
        let key = match (letters.next(), letters.next()) {
            (Some(letter), None) => gdk::keys::Key::from_unicode(letter),
            _ => gdk::keys::Key::from_name(name),
        };
        (key != gdk::keys::constants::VoidSymbol).then(|| Self {
            modifiers,
            key: key.to_lower(),
        })
    }

    fn asked(accelerator: &str) -> Option<Self> {
        Self::joined(&portal_trigger(accelerator), |name| {
            MODIFIERS.iter().position(|(portal, _)| *portal == name)
        })
    }

    fn joined(keys: &str, modifier: impl Fn(&str) -> Option<usize>) -> Option<Self> {
        let (mut modifiers, mut key) = ([false; 4], keys.trim());
        let mut keypad = false;
        while let Some((name, rest)) = key.split_once('+').filter(|(_, rest)| !rest.is_empty()) {
            if name == "Num" {
                keypad = true;
            } else {
                modifiers[modifier(name)?] = true;
            }
            key = rest;
        }
        if keypad {
            Self::new(modifiers, &format!("KP_{key}"))
        } else {
            Self::new(modifiers, key)
        }
    }

    fn kde(keys: &str) -> Option<Self> {
        Self::joined(keys, |name| {
            ["Ctrl", "Alt", "Shift", "Meta"]
                .iter()
                .position(|modifier| *modifier == name)
        })
    }

    fn gtk(keys: &str) -> Option<Self> {
        let (mut modifiers, mut key) = ([false; 4], keys);
        while let Some((name, rest)) = key
            .strip_prefix('<')
            .and_then(|inner| inner.split_once('>'))
        {
            let at = match name.to_ascii_lowercase().as_str() {
                "control" | "ctrl" | "ctl" | "primary" => 0,
                "alt" | "mod1" => 1,
                "shift" | "shft" => 2,
                "super" | "mod4" => 3,
                _ => return None,
            };
            modifiers[at] = true;
            key = rest;
        }
        Self::new(modifiers, key)
    }

    fn is_typed(&self) -> bool {
        self.modifiers == [false; 4] && self.key.to_unicode().is_some_and(char::is_alphanumeric)
    }

    fn name(&self) -> String {
        let key = self.key.name().unwrap_or_default();
        let key = match key.as_str() {
            "Print" => "PrintScreen".to_owned(),
            "Scroll_Lock" => "ScrollLock".to_owned(),
            "Page_Up" => "PageUp".to_owned(),
            "Page_Down" => "PageDown".to_owned(),
            "Return" => "Enter".to_owned(),
            "BackSpace" => "Backspace".to_owned(),
            "space" => "Space".to_owned(),
            name => match name.strip_prefix("KP_") {
                Some(digit) => format!("Numpad{digit}"),
                None => match self.key.to_unicode().filter(|letter| !letter.is_control()) {
                    Some(letter) => letter.to_uppercase().to_string(),
                    None => name.to_owned(),
                },
            },
        };
        MODIFIERS
            .iter()
            .zip(self.modifiers)
            .filter_map(|((_, name), held)| held.then_some(*name))
            .chain([key.as_str()])
            .collect::<Vec<_>>()
            .join("+")
    }
}

fn kept(desktop: Desktop, label: &str) -> Vec<Keys> {
    match desktop {
        Desktop::Gnome => label
            .split_whitespace()
            .filter_map(Keys::gtk)
            .filter(|keys| !keys.is_typed())
            .collect(),
        Desktop::Kde => label.split(", ").filter_map(Keys::kde).collect(),
        Desktop::Other => label
            .split_whitespace()
            .filter_map(|keys| Keys::gtk(keys).or_else(|| Keys::kde(keys)))
            .filter(|keys| !keys.is_typed())
            .collect(),
    }
}

fn change_at(desktop: Desktop) -> &'static str {
    match desktop {
        Desktop::Gnome => {
            "Change them in GNOME's Settings, under Apps → Grab-it → Global Shortcuts."
        }
        Desktop::Kde => "Change them in System Settings, under Keyboard → Shortcuts → Grab-it.",
        Desktop::Other => "Change them in your desktop's shortcut settings.",
    }
}

fn desktop_name(desktop: Desktop) -> &'static str {
    match desktop {
        Desktop::Gnome => "GNOME",
        Desktop::Kde => "KDE Plasma",
        Desktop::Other => "Your desktop",
    }
}

pub fn change_there_too(desktop: Desktop) -> String {
    format!(
        "{} keeps its own list of Grab-it's hotkeys, and a change here does not reach it. {}",
        desktop_name(desktop),
        change_at(desktop)
    )
}

fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn declined(desktop: Desktop) -> Vec<String> {
    let name = desktop_name(desktop);
    vec![match desktop {
        Desktop::Kde => format!(
            "{name} gave Grab-it no hotkeys, because its question about them was cancelled, and it does not ask again. Set them in System Settings, under Keyboard → Shortcuts → Grab-it."
        ),
        Desktop::Gnome | Desktop::Other => format!(
            "{name} gave Grab-it no hotkeys, because its question about them was closed. Restart Grab-it to be asked again. Until then, use the tray menu to capture."
        ),
    }]
}

pub fn review(desktop: Desktop, hotkeys: &Hotkeys, answer: &Answer, held: &[Keys]) -> Review {
    let Answer::Bound(bound) = answer else {
        return Review {
            problems: declined(desktop),
            ..Review::default()
        };
    };
    let mut review = Review::default();
    let (mut none, mut others, mut taken) = (Vec::new(), Vec::new(), Vec::new());
    for (action, name, accelerator) in hotkeys.entries() {
        if !offered_to_desktop(action) {
            continue;
        }
        let label = bound
            .iter()
            .find(|(each, _)| *each == action)
            .map_or("", |(_, label)| label.trim());
        if label.is_empty() {
            none.push(name.to_owned());
            continue;
        }
        let kept = kept(desktop, label);
        let blocked = !kept.is_empty() && kept.iter().all(|keys| held.contains(keys));
        if blocked {
            taken.extend(kept.iter().map(Keys::name));
        } else {
            review.labels.push((action, label.to_owned()));
        }
        if kept.is_empty() {
            review.unreadable = true;
        } else if !Keys::asked(accelerator).is_some_and(|asked| kept.contains(&asked)) {
            let keys: Vec<String> = kept.iter().map(Keys::name).collect();
            others.push(format!("{} for {name}, not {accelerator}", listed(&keys)));
        }
    }
    let name = desktop_name(desktop);
    if !taken.is_empty() {
        review.problems.push(format!(
            "{name} uses {} itself, so those keys do not reach Grab-it. Free them in GNOME's Settings, under Keyboard → View and Customise Shortcuts, then restart Grab-it. Or give Grab-it other keys.",
            listed(&taken)
        ));
    }
    if !none.is_empty() {
        let why = if desktop == Desktop::Kde {
            " Another app, such as Spectacle, may have the keys."
        } else {
            ""
        };
        review
            .problems
            .push(format!("{name} has no keys for {}.{why}", listed(&none)));
    }
    if !others.is_empty() {
        review
            .problems
            .push(format!("{name} uses {}.", others.join("; ")));
    }
    if !review.problems.is_empty() {
        review.problems.push(change_at(desktop).to_owned());
    }
    review
}

pub fn held_by_desktop(desktop: Desktop) -> Vec<Keys> {
    if desktop != Desktop::Gnome {
        return Vec::new();
    }
    let Some(source) = gio::SettingsSchemaSource::default() else {
        return Vec::new();
    };
    GNOME_SCHEMAS
        .iter()
        .filter_map(|id| Some((*id, source.lookup(id, true)?)))
        .flat_map(|(id, schema)| {
            let settings = gio::Settings::new(id);
            schema
                .list_keys()
                .into_iter()
                .filter_map(move |key| settings.value(&key).get::<Vec<String>>())
                .flatten()
                .collect::<Vec<_>>()
        })
        .filter_map(|keys| Keys::gtk(&keys))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;

    fn bound(label: impl Fn(&str) -> String) -> Vec<(HotkeyAction, String)> {
        Hotkeys::default()
            .entries()
            .into_iter()
            .filter(|(action, _, _)| offered_to_desktop(*action))
            .map(|(action, _, accelerator)| (action, label(accelerator)))
            .collect()
    }

    fn on_gnome(accelerator: &str) -> String {
        let keys = accelerator
            .replace("Ctrl+", "<Control>")
            .replace("Alt+", "<Alt>")
            .replace("Shift+", "<Shift>")
            .replace("PrintScreen", "Print");
        format!("Press {keys}")
    }

    fn on_kde(accelerator: &str) -> String {
        accelerator.replace("PrintScreen", "Print")
    }

    fn with(
        mut labels: Vec<(HotkeyAction, String)>,
        action: Action,
        label: &str,
    ) -> Vec<(HotkeyAction, String)> {
        for (each, text) in &mut labels {
            if *each == HotkeyAction::Capture(action) {
                *text = label.to_owned();
            }
        }
        labels
    }

    fn reviewed(desktop: Desktop, bound: Vec<(HotkeyAction, String)>, hotkeys: &Hotkeys) -> Review {
        review(desktop, hotkeys, &Answer::Bound(bound), &[])
    }

    #[test]
    fn keys_the_desktop_kept_as_asked_are_no_problem() {
        let hotkeys = Hotkeys::default();
        for (desktop, labels) in [
            (Desktop::Gnome, bound(on_gnome)),
            (Desktop::Kde, bound(on_kde)),
        ] {
            let review = reviewed(desktop, labels.clone(), &hotkeys);
            assert_eq!(review.problems, Vec::<String>::new());
            assert_eq!(review.labels, labels);
            assert!(!review.unreadable);
        }
    }

    #[test]
    fn every_way_of_writing_a_key_is_the_same_key() {
        for (asked, gnome, kde) in [
            ("PrintScreen", "Print", "Print"),
            ("Alt+PrintScreen", "<Alt>Sys_Req", "Alt+Print"),
            ("Ctrl+Shift+S", "<Shift><Primary>s", "Ctrl+Shift+S"),
            ("Super+2", "<Super>2", "Meta+2"),
            ("Ctrl+,", "<Control>comma", "Ctrl+,"),
            ("Ctrl+PageUp", "<Control>Page_Up", "Ctrl+PgUp"),
            ("Ctrl+Numpad0", "<Control>KP_0", "Ctrl+Num+0"),
            ("Ctrl+Space", "<Control>space", "Ctrl+Space"),
            ("F9", "F9", "F9"),
        ] {
            let asked_for = Keys::asked(asked);
            assert!(asked_for.is_some(), "{asked}");
            assert_eq!(Keys::gtk(gnome), asked_for, "{gnome}");
            assert_eq!(Keys::kde(kde), asked_for, "{kde}");
        }
        assert_eq!(
            Keys::gtk("<Control><Alt>Print").unwrap().name(),
            "Ctrl+Alt+PrintScreen"
        );
        assert_eq!(Keys::kde("Meta+Num+5").unwrap().name(), "Super+Numpad5");
    }

    #[test]
    fn a_hotkey_changed_only_in_settings_says_which_keys_still_work() {
        let changed = Hotkeys {
            region: "Ctrl+Alt+R".into(),
            ..Hotkeys::default()
        };
        for (desktop, labels, place) in [
            (Desktop::Gnome, bound(on_gnome), "Apps → Grab-it"),
            (
                Desktop::Kde,
                bound(on_kde),
                "Keyboard → Shortcuts → Grab-it",
            ),
        ] {
            let review = reviewed(desktop, labels, &changed);
            assert!(
                review.problems[0].contains("PrintScreen for Region, not Ctrl+Alt+R"),
                "{:?}",
                review.problems
            );
            assert!(review.problems[1].contains(place), "{:?}", review.problems);
        }
    }

    #[test]
    fn a_hotkey_changed_on_the_desktop_and_in_settings_is_no_problem() {
        let changed = Hotkeys {
            region: "Ctrl+Alt+R".into(),
            ..Hotkeys::default()
        };
        let labels = with(
            bound(on_gnome),
            Action::Region,
            "Pulsa <Control><Alt>r o <Super>p",
        );
        assert!(
            reviewed(Desktop::Gnome, labels, &changed)
                .problems
                .is_empty()
        );
    }

    #[test]
    fn hotkeys_without_keys_are_named() {
        let labels = with(with(bound(on_kde), Action::Region, ""), Action::Text, "");
        let review = reviewed(Desktop::Kde, labels, &Hotkeys::default());
        assert!(
            review.problems[0].contains("has no keys for Region and Capture text"),
            "{:?}",
            review.problems
        );
        assert!(review.problems[0].contains("Spectacle"));
        assert_eq!(review.labels.len(), bound(on_kde).len() - 2);
    }

    #[test]
    fn keys_gnome_uses_itself_are_not_shown_as_ours() {
        let held: Vec<Keys> = ["Print", "<Shift>Print", "<Alt>Print", "<Super>v"]
            .into_iter()
            .filter_map(Keys::gtk)
            .collect();
        let review = review(
            Desktop::Gnome,
            &Hotkeys::default(),
            &Answer::Bound(bound(on_gnome)),
            &held,
        );
        assert!(
            review.problems[0]
                .contains("GNOME uses PrintScreen, Alt+PrintScreen and Shift+PrintScreen itself"),
            "{:?}",
            review.problems
        );
        for (action, shown) in [
            (Action::Region, false),
            (Action::Window, false),
            (Action::Text, false),
            (Action::Screen, true),
            (Action::AllInOne, true),
        ] {
            let found = review
                .labels
                .iter()
                .any(|(each, _)| *each == HotkeyAction::Capture(action));
            assert_eq!(found, shown, "{action:?}");
        }
    }

    #[test]
    fn a_declined_question_says_how_to_get_hotkeys_back() {
        let problems = |desktop| {
            review(desktop, &Hotkeys::default(), &Answer::Declined, &[])
                .problems
                .join(" ")
        };
        assert!(problems(Desktop::Kde).contains("System Settings, under Keyboard"));
        assert!(problems(Desktop::Gnome).contains("Restart Grab-it to be asked again"));
    }

    #[test]
    fn keys_in_another_language_are_left_alone() {
        let labels = with(bound(on_kde), Action::Region, "Umschalt+Druck");
        let review = reviewed(Desktop::Kde, labels, &Hotkeys::default());
        assert_eq!(review.problems, Vec::<String>::new());
        assert!(review.unreadable);
        assert!(change_there_too(Desktop::Kde).contains("does not reach it"));
    }
}
