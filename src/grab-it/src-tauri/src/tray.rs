use std::{
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tauri::{
    Manager,
    menu::{Menu, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::rt::{AppHandle, MenuItem, Submenu};
use crate::{
    actions::{self, Action},
    feedback, hub, pin, quick,
    recording_editor::RecordingEditorState,
    screen, update, windows,
};

const TRAY_ID: &str = "main";
const RECORD_LABEL: &str = "Record";
const STOP_LABEL: &str = "Stop recording";
const STEPS_LABEL: &str = "Step capture";
const STOP_STEPS_LABEL: &str = "Stop step capture";
const TOOLTIP: &str = "Grab-it";
const STEPS_TOOLTIP: &str = "Grab-it — step capture on";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Hover {
    since: Option<Instant>,
    last: Option<Instant>,
    left: Option<Instant>,
}

pub const HOVER_LEAD: Duration = Duration::from_millis(100);
const HOVER_LIMIT: Duration = Duration::from_secs(10);

static HOVER: Mutex<Hover> = Mutex::new(Hover {
    since: None,
    last: None,
    left: None,
});

fn hover() -> MutexGuard<'static, Hover> {
    HOVER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Hover {
    fn over(&mut self, now: Instant) {
        if self.since.is_none() || self.left.is_some() {
            self.since = Some(now);
            self.left = None;
        }
        self.last = Some(now);
    }

    fn leave(&mut self, now: Instant) {
        self.left = Some(now);
    }
}

fn over_icon(hover: &Hover, at: Instant) -> bool {
    let (Some(since), Some(last)) = (hover.since, hover.last) else {
        return false;
    };
    since.saturating_duration_since(at) <= HOVER_LEAD
        && hover.left.is_none_or(|left| at < left)
        && at.saturating_duration_since(last) <= HOVER_LIMIT
}

pub fn pointer_over_icon(at: Instant) -> bool {
    over_icon(&hover(), at)
}

const DOUBLE_CLICK: Duration = Duration::from_millis(500);

static LAST_CLICK: Mutex<Option<Instant>> = Mutex::new(None);

fn double_click(last: &mut Option<Instant>, now: Instant) -> bool {
    let double = last.is_some_and(|at| now.saturating_duration_since(at) <= DOUBLE_CLICK);
    *last = if double { None } else { Some(now) };
    double
}

pub fn reset_hover() {
    *hover() = Hover::default();
}

pub struct TrayItems {
    chooser: MenuItem,
    record: MenuItem,
    steps: MenuItem,
    unlock: MenuItem,
}

pub fn set_chooser_binding(app: &AppHandle, binding: Option<&str>) {
    if let Some(items) = app.try_state::<TrayItems>() {
        let mut title = String::from("Capture && record…");
        if let Some(label) = binding {
            title.push_str("    ");
            title.push_str(&label.replace('&', "&&"));
        }
        let _ = items.chooser.set_text(title);
    }
}

pub fn set_steps(app: &AppHandle, running: bool) {
    if let Some(items) = app.try_state::<TrayItems>() {
        let label = if running {
            STOP_STEPS_LABEL
        } else {
            STEPS_LABEL
        };
        if let Err(err) = items.steps.set_text(label) {
            eprintln!("Grab-it: could not update the tray menu: {err}");
        }
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tooltip = if running { STEPS_TOOLTIP } else { TOOLTIP };
        if let Err(err) = tray.set_tooltip(Some(tooltip)) {
            eprintln!("Grab-it: could not update the tray tooltip: {err}");
        }
    }
    hub::activity_changed(app);
}

pub fn set_recording(app: &AppHandle, recording: bool) {
    if let Some(items) = app.try_state::<TrayItems>() {
        let label = if recording { STOP_LABEL } else { RECORD_LABEL };
        if let Err(err) = items.record.set_text(label) {
            eprintln!("Grab-it: could not update the tray menu: {err}");
        }
    }
    hub::activity_changed(app);
}

pub fn set_unlock_enabled(app: &AppHandle, enabled: bool) {
    if let Some(items) = app.try_state::<TrayItems>()
        && let Err(err) = items.unlock.set_enabled(enabled)
    {
        eprintln!("Grab-it: could not update the tray menu: {err}");
    }
}
const MENU_ALL_IN_ONE: &str = "all-in-one";
const MENU_REGION: &str = "capture-region";
const MENU_WINDOW: &str = "capture-window";
const MENU_SCREEN: &str = "capture-screen";
const MENU_MONITOR_PREFIX: &str = "capture-monitor-";
const MENU_REPEAT: &str = "capture-repeat";
const MENU_RECORD: &str = "record-gif";
const MENU_STEPS: &str = "step-capture";
const MENU_SCROLL: &str = "scrolling-capture";
const MENU_TEXT: &str = "capture-text";
const MENU_COLOUR: &str = "pick-colour";
const MENU_TIMED_PREFIX: &str = "timed-";
const MENU_UNLOCK: &str = "unlock-pins";
const MENU_LAST: &str = "last-capture";
const MENU_LIBRARY: &str = "library";
const MENU_SETTINGS: &str = "settings";
const MENU_WELCOME: &str = "welcome";
const MENU_UPDATES: &str = "check-updates";
const MENU_REPORT_PROBLEM: &str = "feedback-problem";
const MENU_SUGGEST_IDEA: &str = "feedback-idea";
const MENU_QUIT: &str = "quit";

fn action_for(id: &str) -> Option<Action> {
    match id {
        MENU_ALL_IN_ONE => Some(Action::AllInOne),
        MENU_REGION => Some(Action::Region),
        MENU_WINDOW => Some(Action::Window),
        MENU_SCREEN => Some(Action::Screen),
        MENU_REPEAT => Some(Action::Repeat),
        MENU_RECORD => Some(Action::Record),
        MENU_STEPS => Some(Action::Steps),
        MENU_SCROLL => Some(Action::Scroll),
        MENU_TEXT => Some(Action::Text),
        MENU_COLOUR => Some(Action::Colour),
        _ => id
            .strip_prefix(MENU_MONITOR_PREFIX)
            .and_then(|index| index.parse().ok())
            .map(Action::Monitor),
    }
}

fn timed_action_for(id: &str) -> Option<(Action, Duration)> {
    let (what, seconds) = id.strip_prefix(MENU_TIMED_PREFIX)?.split_once('-')?;
    let action = match what {
        "region" => Action::Region,
        "screen" => Action::Screen,
        _ => return None,
    };
    let seconds: u64 = seconds.parse().ok()?;
    Some((action, Duration::from_secs(seconds)))
}

fn timed_submenu(app: &AppHandle) -> tauri::Result<Submenu> {
    let submenu = Submenu::new(app, "Timed capture", true)?;
    for (what, label, seconds) in [
        ("region", "Region", 3),
        ("region", "Region", 5),
        ("region", "Region", 10),
        ("screen", "Screen", 5),
    ] {
        let item = MenuItem::with_id(
            app,
            format!("{MENU_TIMED_PREFIX}{what}-{seconds}"),
            format!("{label} in {seconds} seconds"),
            true,
            None::<&str>,
        )?;
        submenu.append(&item)?;
    }
    Ok(submenu)
}

fn feedback_submenu(app: &AppHandle) -> tauri::Result<Submenu> {
    let problem = MenuItem::with_id(
        app,
        MENU_REPORT_PROBLEM,
        "Report a problem…",
        true,
        None::<&str>,
    )?;
    let idea = MenuItem::with_id(
        app,
        MENU_SUGGEST_IDEA,
        "Suggest an idea…",
        true,
        None::<&str>,
    )?;
    Submenu::with_items(app, "Send feedback", true, &[&problem, &idea])
}

pub fn monitor_label(monitor: &screen::MonitorInfo) -> String {
    let primary = if monitor.is_primary { ", primary" } else { "" };
    format!(
        "{}. {} ({}×{}{primary})",
        monitor.index + 1,
        monitor.name,
        monitor.width,
        monitor.height
    )
}

static LISTED: Mutex<Vec<screen::MonitorInfo>> = Mutex::new(Vec::new());
static REFRESHING: Mutex<()> = Mutex::new(());

fn listed() -> MutexGuard<'static, Vec<screen::MonitorInfo>> {
    LISTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn monitor_submenu(app: &AppHandle) -> tauri::Result<Submenu> {
    let submenu = Submenu::new(app, "Monitor", true)?;
    let monitors = screen::monitors().unwrap_or_default();
    append_monitors(app, &submenu, &monitors)?;
    *listed() = monitors;
    Ok(submenu)
}

fn append_monitors(
    app: &AppHandle,
    submenu: &Submenu,
    monitors: &[screen::MonitorInfo],
) -> tauri::Result<()> {
    if monitors.is_empty() {
        let item = MenuItem::with_id(
            app,
            format!("{MENU_MONITOR_PREFIX}0"),
            "Choose a monitor…",
            true,
            None::<&str>,
        )?;
        submenu.append(&item)?;
    }
    for monitor in monitors {
        let item = MenuItem::with_id(
            app,
            format!("{MENU_MONITOR_PREFIX}{}", monitor.index),
            monitor_label(monitor),
            true,
            None::<&str>,
        )?;
        submenu.append(&item)?;
    }
    Ok(())
}

fn refresh_monitors(app: &AppHandle, submenu: &Submenu) {
    let (app, submenu) = (app.clone(), submenu.clone());
    std::thread::spawn(move || {
        let _one_at_a_time = REFRESHING
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Ok(monitors) = screen::monitors() else {
            return;
        };
        let before = std::mem::replace(&mut *listed(), monitors.clone());
        if same_labels(&before, &monitors) {
            return;
        }
        let replaced = submenu.items().and_then(|items| {
            for _ in items {
                submenu.remove_at(0)?;
            }
            append_monitors(&app, &submenu, &monitors)
        });
        if let Err(err) = replaced {
            eprintln!("Grab-it: could not list the monitors in the tray menu: {err}");
        }
    });
}

fn same_labels(before: &[screen::MonitorInfo], now: &[screen::MonitorInfo]) -> bool {
    before
        .iter()
        .map(monitor_label)
        .eq(now.iter().map(monitor_label))
}

const MONITOR_GONE: &str =
    "That monitor is no longer connected. Open the menu again to choose one.";

fn monitor_named(
    index: usize,
    listed: &[screen::MonitorInfo],
    now: &[screen::MonitorInfo],
) -> Option<usize> {
    match listed.get(index) {
        Some(wanted) => crate::overlay::same_monitor(wanted, now).map(|monitor| monitor.index),
        None => Some(index),
    }
}

fn capture_listed_monitor(app: &AppHandle, index: usize) {
    let app = app.clone();
    std::thread::spawn(move || {
        let wanted = listed().clone();
        let now = screen::monitors().unwrap_or_default();
        match monitor_named(index, &wanted, &now) {
            Some(index) => actions::start(&app, Action::Monitor(index)),
            None => actions::report_failure(&app, MONITOR_GONE),
        }
    });
}

#[cfg(target_os = "linux")]
fn follow_monitors(app: &AppHandle, submenu: &Submenu) {
    let (app, submenu) = (app.clone(), submenu.clone());
    if let Some(screen) = gtk::gdk::Screen::default() {
        screen.connect_monitors_changed(move |_| refresh_monitors(&app, &submenu));
    }
}

static ASKING: AtomicBool = AtomicBool::new(false);

pub fn quit(app: &AppHandle) {
    if !crate::record::begin_quitting(app) {
        ask_about_exports(app);
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        crate::record::finish_before_quitting(&app, || ask_about_exports(&app));
        if let Err(refused) = crate::closing::finish_windows(&app, crate::steps::Trigger::Click) {
            crate::record::go_on_after_quitting(&app);
            #[cfg(target_os = "macos")]
            mac::stay_open();
            if let Some(window) = app.get_webview_window(&refused) {
                let _ = crate::windows::bring_to_front(&window);
            }
            return;
        }
        #[cfg(target_os = "macos")]
        mac::leave(&app);
        #[cfg(not(target_os = "macos"))]
        app.exit(0);
    });
}

fn ask_about_exports(app: &AppHandle) {
    let Some(label) = app
        .try_state::<RecordingEditorState>()
        .and_then(|state| state.exporting_window())
    else {
        return;
    };
    let window = app.get_webview_window(&label);
    if let Some(window) = &window {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    let mut dialog = app
        .dialog()
        .message(
            "Grab-it is still exporting a video and quits once it is saved. \
             Quitting now cancels the export.",
        )
        .title("Quit during an export?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Quit Now".into(),
            "Quit When Saved".into(),
        ));
    if let Some(window) = &window {
        dialog = dialog.parent(window);
    }
    let app = app.clone();
    dialog.show(move |now| {
        ASKING.store(false, Ordering::SeqCst);
        if now {
            app.state::<RecordingEditorState>().cancel_all();
        } else {
            #[cfg(target_os = "macos")]
            mac::stay_open();
        }
    });
}

#[cfg(target_os = "macos")]
pub use mac::{app_menu, finish_on_terminate};

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    };

    use dispatch2::DispatchQueue;
    use objc2::{
        MainThreadMarker, ffi,
        runtime::{AnyClass, AnyObject, Imp, Sel},
        sel,
    };
    use objc2_app_kit::{NSApplication, NSApplicationTerminateReply};
    use tauri::menu::Menu;

    use super::{MENU_QUIT, quit};
    use crate::rt::{AppHandle, MenuItem, Rt};

    static APP: OnceLock<AppHandle> = OnceLock::new();
    static REPLY_OWED: AtomicBool = AtomicBool::new(false);

    pub fn app_menu(app: &AppHandle) -> tauri::Result<Menu<Rt>> {
        let menu = Menu::default(app)?;
        let first = menu.items()?.into_iter().next();
        if let Some(own) = first.as_ref().and_then(|item| item.as_submenu()) {
            if let Some(last) = own.items()?.len().checked_sub(1) {
                own.remove_at(last)?;
            }
            own.append(&MenuItem::with_id(
                app,
                MENU_QUIT,
                "Quit Grab-it",
                true,
                Some("Cmd+Q"),
            )?)?;
        }
        Ok(menu)
    }

    fn reply(terminate: bool) {
        if REPLY_OWED.swap(false, Ordering::SeqCst)
            && let Some(mtm) = MainThreadMarker::new()
        {
            NSApplication::sharedApplication(mtm).replyToApplicationShouldTerminate(terminate);
        }
    }

    pub(super) fn leave(app: &AppHandle) {
        let app = app.clone();
        DispatchQueue::main().exec_async(move || {
            if REPLY_OWED.load(Ordering::SeqCst) {
                reply(true);
            } else {
                app.exit(0);
            }
        });
    }

    pub(super) fn stay_open() {
        DispatchQueue::main().exec_async(|| reply(false));
    }

    extern "C-unwind" fn should_terminate(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
    ) -> NSApplicationTerminateReply {
        match APP.get() {
            Some(app)
                if crate::record::unfinished(app)
                    || crate::closing::has_windows(app)
                    || crate::steps::is_running() =>
            {
                let waiting = REPLY_OWED.swap(true, Ordering::SeqCst);
                quit(app);
                if waiting {
                    NSApplicationTerminateReply::TerminateCancel
                } else {
                    NSApplicationTerminateReply::TerminateLater
                }
            }
            _ => NSApplicationTerminateReply::TerminateNow,
        }
    }

    pub fn finish_on_terminate(app: &AppHandle) {
        type ShouldTerminate =
            extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> NSApplicationTerminateReply;

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if APP.set(app.clone()).is_err() {
            return;
        }
        let Some(delegate) = NSApplication::sharedApplication(mtm).delegate() else {
            eprintln!("Grab-it: no app delegate; quitting from the Dock loses recordings");
            return;
        };
        let object: &AnyObject = (*delegate).as_ref();
        let class: *const AnyClass = object.class();
        let added = unsafe {
            ffi::class_addMethod(
                class.cast_mut(),
                sel!(applicationShouldTerminate:),
                std::mem::transmute::<ShouldTerminate, Imp>(should_terminate),
                c"Q@:@".as_ptr(),
            )
        };
        if !added.as_bool() {
            eprintln!("Grab-it: quitting from the Dock will not finish recordings");
            return;
        }
        DispatchQueue::main().exec_async(|| {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let application = NSApplication::sharedApplication(mtm);
            if let Some(delegate) = application.delegate() {
                application.setDelegate(None);
                application.setDelegate(Some(&delegate));
            }
        });
    }
}

const CLICK_OPENS_HUB: bool = cfg!(not(target_os = "linux"));

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let all_in_one = MenuItem::with_id(
        app,
        MENU_ALL_IN_ONE,
        "Capture && record…",
        true,
        None::<&str>,
    )?;
    let region = MenuItem::with_id(app, MENU_REGION, "Capture region", true, None::<&str>)?;
    let window = MenuItem::with_id(app, MENU_WINDOW, "Capture window", true, None::<&str>)?;
    let screen_item = MenuItem::with_id(
        app,
        MENU_SCREEN,
        "Capture screen (all monitors)",
        true,
        None::<&str>,
    )?;
    let monitors = monitor_submenu(app)?;
    let repeat = MenuItem::with_id(app, MENU_REPEAT, "Repeat last region", true, None::<&str>)?;
    let timed = timed_submenu(app)?;
    let tools_separator = PredefinedMenuItem::separator(app)?;
    let record = MenuItem::with_id(app, MENU_RECORD, RECORD_LABEL, true, None::<&str>)?;
    let steps = MenuItem::with_id(app, MENU_STEPS, STEPS_LABEL, true, None::<&str>)?;
    let scroll = MenuItem::with_id(app, MENU_SCROLL, "Scrolling capture…", true, None::<&str>)?;
    let text = MenuItem::with_id(app, MENU_TEXT, "Capture text", true, None::<&str>)?;
    let colour = MenuItem::with_id(app, MENU_COLOUR, "Pick a colour", true, None::<&str>)?;
    let unlock = MenuItem::with_id(
        app,
        MENU_UNLOCK,
        "Unlock pinned captures",
        false,
        None::<&str>,
    )?;
    app.manage(TrayItems {
        chooser: all_in_one.clone(),
        record: record.clone(),
        steps: steps.clone(),
        unlock: unlock.clone(),
    });
    let bindings = crate::hotkeys::effective_hotkeys(app.state());
    set_chooser_binding(app, bindings.get("allInOne").map(String::as_str));
    let separator = PredefinedMenuItem::separator(app)?;
    let last = MenuItem::with_id(app, MENU_LAST, "Show last capture", true, None::<&str>)?;
    let library = MenuItem::with_id(app, MENU_LIBRARY, "Open Grab-it…", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, MENU_SETTINGS, "Settings…", true, None::<&str>)?;
    let welcome = MenuItem::with_id(app, MENU_WELCOME, "Shortcuts and tips…", true, None::<&str>)?;
    let updates = MenuItem::with_id(app, MENU_UPDATES, "Check for updates…", true, None::<&str>)?;
    let feedback_menu = feedback_submenu(app)?;
    let separator2 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, MENU_QUIT, "Quit Grab-it", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &region,
            &all_in_one,
            &window,
            &screen_item,
            &monitors,
            &repeat,
            &timed,
            &tools_separator,
            &record,
            &steps,
            &scroll,
            &text,
            &colour,
            &unlock,
            &separator,
            &last,
            &library,
            &settings,
            &welcome,
            &updates,
            &feedback_menu,
            &separator2,
            &quit,
        ],
    )?;

    #[cfg(target_os = "linux")]
    follow_monitors(app, &monitors);
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(TOOLTIP)
        .menu(&menu)
        .show_menu_on_left_click(!CLICK_OPENS_HUB)
        .on_tray_icon_event(move |tray, event| {
            if matches!(event, TrayIconEvent::Enter { .. }) {
                refresh_monitors(tray.app_handle(), &monitors);
            }
            match event {
                TrayIconEvent::Enter { .. }
                | TrayIconEvent::Move { .. }
                | TrayIconEvent::Click { .. } => hover().over(Instant::now()),
                TrayIconEvent::Leave { .. } => hover().leave(Instant::now()),
                _ => {}
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                rect,
                ..
            } = event
                && CLICK_OPENS_HUB
            {
                let app = tray.app_handle();
                let double = double_click(
                    &mut LAST_CLICK
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner()),
                    Instant::now(),
                );
                if double {
                    hub::hide(app);
                    if let Err(err) = windows::show_library(app) {
                        eprintln!("Grab-it: could not open the Library: {err}");
                    }
                } else {
                    hub::toggle(app, Some(rect));
                }
            }
        })
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_SETTINGS => {
                if let Err(err) = windows::show_settings(app) {
                    eprintln!("Grab-it: could not open Settings: {err}");
                }
            }
            MENU_WELCOME => {
                if let Err(err) = windows::show_welcome(app) {
                    eprintln!("Grab-it: could not open the welcome window: {err}");
                }
            }
            MENU_UPDATES => update::user_check(app),
            MENU_REPORT_PROBLEM => feedback::open(app, feedback::Form::Problem),
            MENU_SUGGEST_IDEA => feedback::open(app, feedback::Form::Idea),
            MENU_UNLOCK => pin::unlock_all(app),
            MENU_LIBRARY => {
                if let Err(err) = windows::show_library(app) {
                    eprintln!("Grab-it: could not open the Library: {err}");
                }
            }
            MENU_LAST => {
                let app = app.clone();
                std::thread::spawn(move || {
                    if !quick::show_last(&app) {
                        quick::show(
                            &app,
                            quick::QuickItem::Notice {
                                title: "No capture yet".into(),
                                message: "Your next capture will show up here.".into(),
                            },
                        );
                    }
                });
            }
            MENU_QUIT => self::quit(app),
            id => {
                if let Some((action, delay)) = timed_action_for(id) {
                    actions::start_after(app, action, delay);
                } else if id == MENU_STEPS {
                    crate::steps::toggle(app, crate::steps::Trigger::Click);
                } else if let Some(Action::Monitor(index)) = action_for(id) {
                    capture_listed_monitor(app, index);
                } else if let Some(action) = action_for(id) {
                    actions::start(app, action);
                }
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_click_soon_after_the_first_is_a_double_click() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut last = None;
        assert!(!double_click(&mut last, at(0)));
        assert!(double_click(&mut last, at(500)));
        assert!(!double_click(&mut last, at(700)));
        assert!(!double_click(&mut last, at(1201)));
        assert!(!double_click(&mut last, at(1702)));
        assert!(double_click(&mut last, at(1800)));
    }

    #[test]
    fn clicks_count_as_on_the_icon_only_while_hovered() {
        let start = Instant::now();
        let at = |millis: u64| start + Duration::from_millis(millis);
        let mut hover = Hover::default();
        assert!(!over_icon(&hover, at(1000)));

        hover.over(at(1000));
        hover.over(at(1500));
        assert_eq!(hover.since, Some(at(1000)));
        assert!(over_icon(&hover, at(1000)));
        assert!(over_icon(&hover, at(2000)));
        assert!(over_icon(&hover, at(900)));
        assert!(!over_icon(&hover, at(899)));
        assert!(over_icon(&hover, at(11_500)));
        assert!(!over_icon(&hover, at(11_501)));

        hover.leave(at(3000));
        assert!(over_icon(&hover, at(2999)));
        assert!(!over_icon(&hover, at(3000)));
        assert!(!over_icon(&hover, at(4000)));

        hover.over(at(5000));
        assert_eq!(hover.since, Some(at(5000)));
        assert_eq!(hover.left, None);
        assert!(!over_icon(&hover, at(4000)));
        assert!(over_icon(&hover, at(4950)));
        assert!(over_icon(&hover, at(5200)));
    }

    #[test]
    fn menu_ids_map_to_captures() {
        assert_eq!(action_for(MENU_ALL_IN_ONE), Some(Action::AllInOne));
        assert_eq!(action_for(MENU_STEPS), Some(Action::Steps));
        assert_eq!(action_for(MENU_SCROLL), Some(Action::Scroll));
        assert_eq!(action_for(MENU_REGION), Some(Action::Region));
        assert_eq!(action_for(MENU_WINDOW), Some(Action::Window));
        assert_eq!(action_for(MENU_SCREEN), Some(Action::Screen));
        assert_eq!(action_for("capture-monitor-2"), Some(Action::Monitor(2)));
        assert_eq!(action_for("capture-monitor-x"), None);
        assert_eq!(action_for(MENU_SETTINGS), None);
        assert_eq!(action_for(MENU_LIBRARY), None);
        assert_eq!(action_for(MENU_REPEAT), Some(Action::Repeat));
        assert_eq!(action_for(MENU_RECORD), Some(Action::Record));
        assert_eq!(action_for(MENU_TEXT), Some(Action::Text));
        assert_eq!(action_for(MENU_COLOUR), Some(Action::Colour));
        assert_eq!(action_for(MENU_LAST), None);
        assert_eq!(action_for(MENU_UPDATES), None);
        assert_eq!(action_for(MENU_UNLOCK), None);
        assert_eq!(action_for(MENU_REPORT_PROBLEM), None);
        assert_eq!(action_for(MENU_SUGGEST_IDEA), None);
        assert_eq!(timed_action_for(MENU_REPORT_PROBLEM), None);
        assert_eq!(timed_action_for(MENU_SUGGEST_IDEA), None);
    }

    #[test]
    fn timed_ids_carry_the_capture_and_the_delay() {
        assert_eq!(
            timed_action_for("timed-region-3"),
            Some((Action::Region, Duration::from_secs(3)))
        );
        assert_eq!(
            timed_action_for("timed-screen-5"),
            Some((Action::Screen, Duration::from_secs(5)))
        );
        assert_eq!(timed_action_for("timed-window-5"), None);
        assert_eq!(timed_action_for("timed-region-soon"), None);
        assert_eq!(timed_action_for(MENU_REGION), None);
        assert_eq!(action_for("timed-region-3"), None);
    }

    #[test]
    fn monitor_labels_count_from_one() {
        let monitor = screen::MonitorInfo {
            index: 0,
            name: "DP-1".into(),
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
            scale_factor: 1.0,
            is_primary: true,
        };
        assert_eq!(monitor_label(&monitor), "1. DP-1 (2560×1440, primary)");
    }

    #[test]
    fn a_monitor_entry_captures_the_display_it_names() {
        let monitor = |index: usize, name: &str, x: i32| screen::MonitorInfo {
            index,
            name: name.into(),
            x,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 1.0,
            is_primary: index == 0,
        };
        let listed = [
            monitor(0, "eDP-1", 0),
            monitor(1, "DP-1", 1920),
            monitor(2, "DP-2", 3840),
        ];
        let unplugged = [monitor(0, "eDP-1", 0), monitor(1, "DP-2", 1920)];
        assert_eq!(monitor_named(2, &listed, &unplugged), Some(1));
        assert_eq!(monitor_named(1, &listed, &unplugged), None);
        assert_eq!(monitor_named(0, &[], &unplugged), Some(0));
        assert!(same_labels(&listed, &listed));
        assert!(!same_labels(&listed, &unplugged));
        assert!(!same_labels(&unplugged, &listed));
    }
}
