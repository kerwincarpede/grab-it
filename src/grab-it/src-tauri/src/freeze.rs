use std::{
    ffi::c_void,
    sync::{Arc, Mutex, MutexGuard, Once, mpsc},
    time::Duration,
};

use ::windows::{
    Win32::{
        Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM},
        Graphics::{
            Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute},
            Gdi::{
                AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, BitBlt,
                CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
                GdiFlush, GetWindowDC, HBITMAP, HDC, HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GetDesktopWindow, RegisterClassW,
            SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, ShowWindow,
            ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
    core::{PCWSTR, w},
};
use image::RgbaImage;

use crate::rt::AppHandle;
use crate::{capture::bgra_to_rgba, screen::MonitorInfo};

const CLASS: PCWSTR = w!("GrabItFrozenScreen");

const SHOW_TIMEOUT: Duration = Duration::from_secs(1);

struct Shot {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    bits: *const u8,
    width: i32,
    height: i32,
}

unsafe impl Send for Shot {}
unsafe impl Sync for Shot {}

impl Shot {
    fn take(monitor: &MonitorInfo) -> Result<Self, String> {
        let width = i32::try_from(monitor.width).unwrap_or(0);
        let height = i32::try_from(monitor.height).unwrap_or(0);
        if width <= 0 || height <= 0 {
            return Err("a monitor has no size".into());
        }
        unsafe {
            let desktop = GetDesktopWindow();
            let screen = GetWindowDC(Some(desktop));
            if screen.is_invalid() {
                return Err("could not read the screen".into());
            }
            let shot = Self::blank(screen, width, height).and_then(|shot| {
                BitBlt(
                    shot.dc,
                    0,
                    0,
                    width,
                    height,
                    Some(screen),
                    monitor.x,
                    monitor.y,
                    SRCCOPY,
                )
                .map_err(|err| format!("could not capture the screen: {err}"))?;
                let _ = GdiFlush();
                Ok(shot)
            });
            ReleaseDC(Some(desktop), screen);
            shot
        }
    }

    unsafe fn blank(screen: HDC, width: i32, height: i32) -> Result<Self, String> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(Some(screen));
            if dc.is_invalid() {
                return Err("could not make a bitmap for the screen".into());
            }
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            {
                Ok(bitmap) if !bits.is_null() => bitmap,
                Ok(bitmap) => {
                    let _ = DeleteObject(bitmap.into());
                    let _ = DeleteDC(dc);
                    return Err("could not make a bitmap for the screen".into());
                }
                Err(err) => {
                    let _ = DeleteDC(dc);
                    return Err(format!("could not make a bitmap for the screen: {err}"));
                }
            };
            let previous = SelectObject(dc, bitmap.into());
            Ok(Self {
                dc,
                bitmap,
                previous,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }

    fn to_rgba(&self) -> Result<RgbaImage, String> {
        let (width, height) = (self.width as u32, self.height as u32);
        let length = width as usize * height as usize * 4;
        let bgra = unsafe { std::slice::from_raw_parts(self.bits, length) };
        RgbaImage::from_raw(width, height, bgra_to_rgba(bgra))
            .ok_or_else(|| "could not read the captured screen".to_string())
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

type Handle = isize;

fn hwnd(handle: Handle) -> HWND {
    HWND(handle as *mut c_void)
}

#[derive(Default)]
struct Windows {
    closed: bool,
    shown: Vec<(usize, Handle)>,
}

pub struct Freeze {
    app: AppHandle,
    windows: Arc<Mutex<Windows>>,
}

fn lock(windows: &Mutex<Windows>) -> MutexGuard<'_, Windows> {
    windows.lock().unwrap_or_else(|p| p.into_inner())
}

impl Freeze {
    fn new(app: &AppHandle) -> Self {
        Self {
            app: app.clone(),
            windows: Arc::default(),
        }
    }

    fn show(&self, monitor: &MonitorInfo, shot: &Arc<Shot>) -> Result<(), String> {
        let (done, shown) = mpsc::channel();
        let windows = Arc::clone(&self.windows);
        let (monitor, shot) = (monitor.clone(), Arc::clone(shot));
        self.app
            .run_on_main_thread(move || {
                let mut windows = lock(&windows);
                let result = if windows.closed {
                    Err("the selection ended".to_string())
                } else {
                    show(&monitor, &shot).map(|handle| windows.shown.push((monitor.index, handle)))
                };
                let _ = done.send(result);
            })
            .map_err(|err| err.to_string())?;
        shown
            .recv_timeout(SHOW_TIMEOUT)
            .map_err(|_| "the frozen screen took too long to show".to_string())?
    }

    pub fn order(&self) -> Order {
        Order(Arc::clone(&self.windows))
    }

    pub fn close(&self) {
        let windows = Arc::clone(&self.windows);
        let _ = self.app.run_on_main_thread(move || {
            let mut windows = lock(&windows);
            windows.closed = true;
            for (_, handle) in windows.shown.drain(..) {
                unsafe {
                    let _ = DestroyWindow(hwnd(handle));
                }
            }
        });
    }
}

impl Drop for Freeze {
    fn drop(&mut self) {
        self.close();
    }
}

pub struct Order(Arc<Mutex<Windows>>);

impl Order {
    pub fn keep_under(&self, monitor: usize, above: *mut c_void) {
        let windows = lock(&self.0);
        for &(_, handle) in windows.shown.iter().filter(|(index, _)| *index == monitor) {
            unsafe {
                let _ = SetWindowPos(
                    hwnd(handle),
                    Some(HWND(above)),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

pub fn capture_monitors(
    app: &AppHandle,
) -> Result<(Vec<(MonitorInfo, RgbaImage)>, Freeze), String> {
    let monitors = crate::screen::monitors()?;
    let freeze = Freeze::new(app);
    let mut shots = Vec::with_capacity(monitors.len());
    for monitor in monitors {
        let shot = Arc::new(Shot::take(&monitor)?);
        freeze.show(&monitor, &shot)?;
        shots.push((monitor, shot));
    }
    let frames = shots
        .into_iter()
        .map(|(monitor, shot)| shot.to_rgba().map(|image| (monitor, image)))
        .collect::<Result<Vec<_>, String>>()?;
    Ok((frames, freeze))
}

pub fn without_transitions(window: *mut c_void) {
    set_transitions(window, false);
}

pub fn set_transitions(window: *mut c_void, enabled: bool) {
    let disabled: i32 = i32::from(!enabled);
    unsafe {
        let _ = DwmSetWindowAttribute(
            HWND(window),
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&raw const disabled).cast(),
            size_of::<i32>() as u32,
        );
    }
}

fn instance() -> Result<HINSTANCE, String> {
    static REGISTER: Once = Once::new();
    let instance: HINSTANCE = unsafe { GetModuleHandleW(PCWSTR::null()) }
        .map_err(|err| err.to_string())?
        .into();
    REGISTER.call_once(|| unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&raw const class);
    });
    Ok(instance)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn show(monitor: &MonitorInfo, shot: &Shot) -> Result<Handle, String> {
    let instance = instance()?;
    unsafe {
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("Grab-it frozen screen"),
            WS_POPUP,
            monitor.x,
            monitor.y,
            shot.width,
            shot.height,
            None,
            None,
            Some(instance),
            None,
        )
        .map_err(|err| format!("could not make the frozen screen: {err}"))?;
        without_transitions(window.0);
        let place = POINT {
            x: monitor.x,
            y: monitor.y,
        };
        let size = SIZE {
            cx: shot.width,
            cy: shot.height,
        };
        let origin = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 0,
        };
        if let Err(err) = UpdateLayeredWindow(
            window,
            None,
            Some(&raw const place),
            Some(&raw const size),
            Some(shot.dc),
            Some(&raw const origin),
            COLORREF(0),
            Some(&raw const blend),
            ULW_ALPHA,
        ) {
            let _ = DestroyWindow(window);
            return Err(format!("could not draw the frozen screen: {err}"));
        }
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        Ok(window.0 as Handle)
    }
}
