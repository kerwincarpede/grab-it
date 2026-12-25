use std::{ffi::c_void, sync::OnceLock};

use crate::rt::{AppHandle, WebviewWindow};
use objc2::{
    msg_send,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_core_foundation::{CGPoint, CGRect};

const ACTIVATE_IGNORING_OTHERS: usize = 1 << 1;
const BORDERLESS: usize = 0;
const ASSIGN: usize = 0;

static MARK: u8 = 0;

unsafe extern "C" {
    fn objc_setAssociatedObject(
        object: *mut AnyObject,
        key: *const c_void,
        value: *mut AnyObject,
        policy: usize,
    );
    fn objc_getAssociatedObject(object: *mut AnyObject, key: *const c_void) -> *mut AnyObject;
    fn class_getInstanceMethod(class: *const AnyClass, sel: Sel) -> *mut c_void;
    fn method_setImplementation(method: *mut c_void, imp: Imp) -> Option<Imp>;
}

type Getter = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool;

static NONACTIVATING_ORIGINAL: OnceLock<Getter> = OnceLock::new();
static MAIN_ORIGINAL: OnceLock<Getter> = OnceLock::new();
static INSTALLED: OnceLock<bool> = OnceLock::new();

fn is_marked(window: *mut AnyObject) -> bool {
    !unsafe { objc_getAssociatedObject(window, (&raw const MARK).cast()) }.is_null()
}

unsafe extern "C-unwind" fn is_nonactivating_panel(this: *mut AnyObject, cmd: Sel) -> Bool {
    if is_marked(this) {
        return Bool::YES;
    }
    match NONACTIVATING_ORIGINAL.get() {
        Some(original) => unsafe { original(this, cmd) },
        None => Bool::NO,
    }
}

unsafe extern "C-unwind" fn can_become_main(this: *mut AnyObject, cmd: Sel) -> Bool {
    if is_marked(this) {
        return Bool::NO;
    }
    match MAIN_ORIGINAL.get() {
        Some(original) => unsafe { original(this, cmd) },
        None => Bool::NO,
    }
}

unsafe fn replace(class: &AnyClass, sel: Sel, with: Getter, original: &OnceLock<Getter>) -> bool {
    unsafe {
        let method = class_getInstanceMethod(class, sel);
        if method.is_null() {
            return false;
        }
        let old = method_setImplementation(method, std::mem::transmute::<Getter, Imp>(with));
        match old {
            Some(old) => original
                .set(std::mem::transmute::<Imp, Getter>(old))
                .is_ok(),
            None => false,
        }
    }
}

unsafe fn install(ns_window: *mut AnyObject) -> bool {
    *INSTALLED.get_or_init(|| {
        let Some(window) = AnyClass::get(c"NSWindow") else {
            return false;
        };
        if window
            .instance_method(sel!(_setPreventsActivation:))
            .is_none()
        {
            return false;
        }
        unsafe {
            let class = (*ns_window).class();
            replace(
                class,
                sel!(canBecomeMainWindow),
                can_become_main,
                &MAIN_ORIGINAL,
            ) && replace(
                window,
                sel!(_isNonactivatingPanel),
                is_nonactivating_panel,
                &NONACTIVATING_ORIGINAL,
            )
        }
    })
}

fn ns_window(window: &WebviewWindow) -> *mut AnyObject {
    window
        .ns_window()
        .map(|ns_window| ns_window.cast::<AnyObject>())
        .unwrap_or(std::ptr::null_mut())
}

pub fn make_panel(window: &WebviewWindow) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        let ns_window = ns_window(&target);
        if ns_window.is_null() || !unsafe { install(ns_window) } {
            return;
        }
        unsafe {
            let _: () = msg_send![ns_window, _setPreventsActivation: Bool::YES];
            let responder: *mut AnyObject = msg_send![ns_window, firstResponder];
            let _: () = msg_send![ns_window, setStyleMask: BORDERLESS];
            if !responder.is_null() {
                let _: Bool = msg_send![ns_window, makeFirstResponder: responder];
            }
            let mark: *const AnyClass = objc2::class!(NSObject);
            objc_setAssociatedObject(
                ns_window,
                (&raw const MARK).cast(),
                mark.cast_mut().cast(),
                ASSIGN,
            );
        }
    })
}

pub fn focus(window: &WebviewWindow) -> tauri::Result<()> {
    let target = window.clone();
    window.run_on_main_thread(move || {
        let ns_window = ns_window(&target);
        if ns_window.is_null() || !is_marked(ns_window) {
            let _ = target.set_focus();
            return;
        }
        unsafe {
            let _: () = msg_send![ns_window, orderFrontRegardless];
            let _: () = msg_send![ns_window, makeKeyWindow];
        }
        let _ = target.with_webview(|webview| {
            let web_view = webview.inner().cast::<AnyObject>();
            let ns_window = webview.ns_window().cast::<AnyObject>();
            if web_view.is_null() || ns_window.is_null() {
                return;
            }
            unsafe {
                let _: Bool = msg_send![ns_window, makeFirstResponder: web_view];
            }
        });
    })
}

pub fn focus_under_pointer(windows: &[WebviewWindow]) {
    let (pressed, pointer) = unsafe {
        let pressed: usize = msg_send![objc2::class!(NSEvent), pressedMouseButtons];
        let pointer: CGPoint = msg_send![objc2::class!(NSEvent), mouseLocation];
        (pressed, pointer)
    };
    if pressed != 0 {
        return;
    }
    for window in windows {
        let ns_window = ns_window(window);
        if ns_window.is_null() || !is_marked(ns_window) {
            continue;
        }
        let (visible, key, frame) = unsafe {
            let visible: Bool = msg_send![ns_window, isVisible];
            let key: Bool = msg_send![ns_window, isKeyWindow];
            let frame: CGRect = msg_send![ns_window, frame];
            (visible.as_bool(), key.as_bool(), frame)
        };
        if !visible || !holds(frame, pointer) {
            continue;
        }
        if !key {
            let _ = focus(window);
        }
        return;
    }
}

fn holds(frame: CGRect, point: CGPoint) -> bool {
    point.x >= frame.origin.x
        && point.x < frame.origin.x + frame.size.width
        && point.y >= frame.origin.y
        && point.y < frame.origin.y + frame.size.height
}

pub fn reactivate(app: &AppHandle, previous: u32) {
    let Ok(previous) = i32::try_from(previous) else {
        return;
    };
    let _ = app.run_on_main_thread(move || unsafe {
        let workspace: *mut AnyObject = msg_send![objc2::class!(NSWorkspace), sharedWorkspace];
        let front: *mut AnyObject = msg_send![workspace, frontmostApplication];
        if front.is_null() {
            return;
        }
        let front_pid: i32 = msg_send![front, processIdentifier];
        if i64::from(front_pid) != i64::from(std::process::id()) {
            return;
        }
        let running: *mut AnyObject = msg_send![
            objc2::class!(NSRunningApplication),
            runningApplicationWithProcessIdentifier: previous
        ];
        if running.is_null() {
            return;
        }
        let ns_app: *mut AnyObject = msg_send![objc2::class!(NSApplication), sharedApplication];
        let can_yield: Bool = msg_send![
            ns_app,
            respondsToSelector: sel!(yieldActivationToApplication:)
        ];
        if can_yield.as_bool() {
            let _: () = msg_send![ns_app, yieldActivationToApplication: running];
        }
        let _: bool = msg_send![running, activateWithOptions: ACTIVATE_IGNORING_OTHERS];
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_foundation::CGSize;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> CGRect {
        CGRect {
            origin: CGPoint { x, y },
            size: CGSize { width, height },
        }
    }

    #[test]
    fn a_point_is_held_by_the_frame_it_is_in() {
        let main = rect(0.0, 0.0, 3360.0, 1890.0);
        let beside = rect(3360.0, 561.0, 2056.0, 1329.0);
        let pointer = CGPoint {
            x: 4000.0,
            y: 900.0,
        };
        assert!(!holds(main, pointer));
        assert!(holds(beside, pointer));
    }

    #[test]
    fn a_shared_edge_belongs_to_one_frame() {
        let main = rect(0.0, 0.0, 3360.0, 1890.0);
        let beside = rect(3360.0, 0.0, 2056.0, 1329.0);
        let edge = CGPoint {
            x: 3360.0,
            y: 100.0,
        };
        assert!(!holds(main, edge));
        assert!(holds(beside, edge));
    }
}
