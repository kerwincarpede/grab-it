use std::path::PathBuf;

use image::RgbaImage;
use tauri_plugin_clipboard_manager::ClipboardExt;

use crate::{
    clipboard_sound::{self, CopySound},
    rt::AppHandle,
};

pub fn copy_text(app: &AppHandle, text: &str) -> tauri_plugin_clipboard_manager::Result<()> {
    CopySound::Confirm.written(app.clipboard().write_text(text), || {
        clipboard_sound::confirm(app)
    })
}

pub fn copy_tidied_text(
    app: &AppHandle,
    ocr_text: &str,
    answer: Option<&str>,
) -> tauri_plugin_clipboard_manager::Result<()> {
    write_tidied_text(
        ocr_text,
        answer,
        |text| app.clipboard().write_text(text),
        || clipboard_sound::confirm(app),
    )
}

fn write_tidied_text<E>(
    ocr_text: &str,
    answer: Option<&str>,
    write: impl FnOnce(&str) -> Result<(), E>,
    confirm: impl FnOnce(),
) -> Result<(), E> {
    if let Some(text) = answer {
        CopySound::tidied(ocr_text).written(write(text), confirm)?;
    }
    Ok(())
}

pub fn copy_guide(
    app: &AppHandle,
    html: String,
    text: String,
) -> tauri_plugin_clipboard_manager::Result<()> {
    write_guide(
        html,
        text,
        |html, text| app.clipboard().write_html(html, text),
        || clipboard_sound::confirm(app),
    )
}

fn write_guide<E>(
    html: String,
    text: String,
    write: impl FnOnce(String, Option<String>) -> Result<(), E>,
    confirm: impl FnOnce(),
) -> Result<(), E> {
    CopySound::Confirm.written(write(html, Some(text)), confirm)
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn png_bytes(image: &RgbaImage) -> Result<Vec<u8>, String> {
    crate::capture::encode_png_fast(image)
        .map_err(|err| format!("could not encode the clipboard image: {err}"))
}

pub fn copy_image(app: &AppHandle, image: &RgbaImage) -> Result<(), String> {
    copy_image_with_png(app, image, None)
}

pub(crate) fn copy_image_with_png(
    app: &AppHandle,
    image: &RgbaImage,
    png: Option<Vec<u8>>,
) -> Result<(), String> {
    CopySound::Confirm.written(write_image(app, image, png), || {
        clipboard_sound::confirm(app)
    })
}

fn write_image(app: &AppHandle, image: &RgbaImage, png: Option<Vec<u8>>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let png = match png {
            Some(bytes) => bytes,
            None => png_bytes(image)?,
        };
        let tiff = mac::tiff_bytes(&png);
        on_main_thread(app, move || mac::write_image(png, tiff))
    }
    #[cfg(target_os = "linux")]
    if !crate::portal::is_wayland() {
        let png = match png {
            Some(bytes) => bytes,
            None => png_bytes(image)?,
        };
        return on_main_thread(app, move || linux::write_image(png));
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = png;
        let clip = tauri::image::Image::new(image.as_raw(), image.width(), image.height());
        app.clipboard()
            .write_image(&clip)
            .map_err(|err| format!("could not copy to the clipboard: {err}"))
    }
}

pub fn copy_files(app: &AppHandle, paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("Nothing to copy.".into());
    }
    CopySound::Confirm.written(write_files(app, paths.to_vec()), || {
        clipboard_sound::confirm(app)
    })
}

fn write_files(app: &AppHandle, paths: Vec<PathBuf>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        on_main_thread(app, move || linux::write(&paths))
    }
    #[cfg(target_os = "macos")]
    {
        on_main_thread(app, move || mac::write(&paths))
    }
    #[cfg(target_os = "windows")]
    {
        let _ = app;
        win::write(&paths)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = (app, paths);
        Err("Copying files is not available on this system.".into())
    }
}

#[cfg(target_os = "linux")]
pub fn hand_over() {
    if gtk::is_initialized_main_thread() && !crate::portal::is_wayland() {
        linux::hand_over();
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn on_main_thread(
    app: &AppHandle,
    job: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<(), String> {
    let (send, receive) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = send.send(job());
    })
    .map_err(|err| format!("could not copy the file: {err}"))?;
    receive
        .recv()
        .map_err(|_| "could not copy the file".to_owned())?
}

#[cfg(any(target_os = "linux", test))]
fn file_uri(path: &std::path::Path) -> String {
    #[cfg(unix)]
    let bytes = {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    };
    #[cfg(not(unix))]
    let bytes = path.to_string_lossy().replace('\\', "/").into_bytes();
    let mut uri = String::from("file://");
    if !bytes.starts_with(b"/") {
        uri.push('/');
    }
    for byte in bytes {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            uri.push(byte as char);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

#[cfg(any(target_os = "linux", test))]
fn uri_list(uris: &[String]) -> String {
    uris.iter().map(|uri| format!("{uri}\r\n")).collect()
}

#[cfg(any(target_os = "linux", test))]
fn gnome_copied_files(uris: &[String]) -> String {
    let mut body = String::from("copy");
    for uri in uris {
        body.push('\n');
        body.push_str(uri);
    }
    body
}

#[cfg(any(target_os = "windows", test))]
fn drop_files(names: &[Vec<u16>]) -> Vec<u8> {
    const HEADER: u32 = 20;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&HEADER.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&1i32.to_le_bytes());
    for name in names {
        for unit in name.iter().chain(std::iter::once(&0)) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

#[cfg(target_os = "linux")]
mod linux {
    use std::path::PathBuf;

    use gtk::{Clipboard, TargetEntry, TargetFlags, gdk, glib::translate::ToGlibPtr};

    const GNOME: u32 = 0;
    const URI_LIST: u32 = 1;
    const TEXT: u32 = 2;

    pub fn write_image(png: Vec<u8>) -> Result<(), String> {
        let targets = [TargetEntry::new("image/png", TargetFlags::empty(), 0)];
        let clipboard = Clipboard::get(&gdk::SELECTION_CLIPBOARD);
        let taken = clipboard.set_with_data(&targets, move |_, selection, _| {
            selection.set(&selection.target(), 8, &png);
        });
        if !taken {
            return Err("could not copy the image to the clipboard".into());
        }
        keep_after_quitting(&clipboard);
        Ok(())
    }

    pub fn hand_over() {
        Clipboard::get(&gdk::SELECTION_CLIPBOARD).store();
    }

    pub fn write(paths: &[PathBuf]) -> Result<(), String> {
        let uris: Vec<String> = paths.iter().map(|path| super::file_uri(path)).collect();
        let gnome = super::gnome_copied_files(&uris);
        let list = super::uri_list(&uris);
        let text = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        let targets = [
            TargetEntry::new("x-special/gnome-copied-files", TargetFlags::empty(), GNOME),
            TargetEntry::new("text/uri-list", TargetFlags::empty(), URI_LIST),
            TargetEntry::new("UTF8_STRING", TargetFlags::empty(), TEXT),
            TargetEntry::new("text/plain;charset=utf-8", TargetFlags::empty(), TEXT),
            TargetEntry::new("text/plain", TargetFlags::empty(), TEXT),
        ];
        let clipboard = Clipboard::get(&gdk::SELECTION_CLIPBOARD);
        let taken = clipboard.set_with_data(&targets, move |_, selection, info| {
            let body = match info {
                GNOME => &gnome,
                URI_LIST => &list,
                _ => &text,
            };
            selection.set(&selection.target(), 8, body.as_bytes());
        });
        if !taken {
            return Err("could not copy the file to the clipboard".into());
        }
        keep_after_quitting(&clipboard);
        Ok(())
    }

    fn keep_after_quitting(clipboard: &Clipboard) {
        unsafe {
            gtk::ffi::gtk_clipboard_set_can_store(clipboard.to_glib_none().0, std::ptr::null(), 0);
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::PathBuf;

    use objc2::{AnyThread, rc::autoreleasepool, runtime::ProtocolObject};
    use objc2_app_kit::{
        NSImage, NSPasteboard, NSPasteboardItem, NSPasteboardTypePNG, NSPasteboardTypeTIFF,
        NSPasteboardWriting,
    };
    use objc2_foundation::{NSArray, NSData, NSString, NSURL};

    pub fn tiff_bytes(png: &[u8]) -> Option<Vec<u8>> {
        autoreleasepool(|_| {
            let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(png))?;
            Some(image.TIFFRepresentation()?.to_vec())
        })
    }

    pub fn write_image(png: Vec<u8>, tiff: Option<Vec<u8>>) -> Result<(), String> {
        let item = NSPasteboardItem::new();
        if !item.setData_forType(&NSData::from_vec(png), unsafe { NSPasteboardTypePNG }) {
            return Err("could not put the PNG on the clipboard".into());
        }
        if let Some(tiff) = tiff {
            item.setData_forType(&NSData::from_vec(tiff), unsafe { NSPasteboardTypeTIFF });
        }
        let objects = NSArray::from_slice(&[ProtocolObject::from_ref(&*item)]);
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        if pasteboard.writeObjects(&objects) {
            Ok(())
        } else {
            Err("could not copy the image to the clipboard".into())
        }
    }

    pub fn write(paths: &[PathBuf]) -> Result<(), String> {
        let urls: Vec<_> = paths
            .iter()
            .map(|path| NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())))
            .collect();
        let writers: Vec<&ProtocolObject<dyn NSPasteboardWriting>> = urls
            .iter()
            .map(|url| ProtocolObject::from_ref(&**url))
            .collect();
        let objects = NSArray::from_slice(&writers);
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        let written = pasteboard.writeObjects(&objects);
        if written {
            Ok(())
        } else {
            Err("could not copy the file to the clipboard".into())
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::{os::windows::ffi::OsStrExt, path::PathBuf, thread, time::Duration};

    use ::windows::Win32::{
        Foundation::{GlobalFree, HANDLE, HGLOBAL},
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_HDROP,
        },
    };

    const OPEN_TRIES: u32 = 10;
    const OPEN_WAIT: Duration = Duration::from_millis(20);

    pub fn write(paths: &[PathBuf]) -> Result<(), String> {
        let names: Vec<Vec<u16>> = paths
            .iter()
            .map(|path| path.as_os_str().encode_wide().collect())
            .collect();
        let bytes = super::drop_files(&names);
        let fail = |err: ::windows::core::Error| {
            format!("could not copy the file to the clipboard: {err}")
        };
        unsafe {
            let memory: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(fail)?;
            let target = GlobalLock(memory) as *mut u8;
            if target.is_null() {
                let _ = GlobalFree(Some(memory));
                return Err("could not copy the file to the clipboard".into());
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            let _ = GlobalUnlock(memory);

            let mut opened = OpenClipboard(None);
            for _ in 1..OPEN_TRIES {
                if opened.is_ok() {
                    break;
                }
                thread::sleep(OPEN_WAIT);
                opened = OpenClipboard(None);
            }
            if let Err(err) = opened {
                let _ = GlobalFree(Some(memory));
                return Err(fail(err));
            }
            let set = EmptyClipboard()
                .and_then(|()| SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(memory.0))));
            let _ = CloseClipboard();
            if let Err(err) = set {
                let _ = GlobalFree(Some(memory));
                return Err(fail(err));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guide_writes_both_formats_and_confirms_only_one_successful_copy() {
        for result in [Ok(()), Err("clipboard unavailable")] {
            let mut writes = 0;
            let mut confirmations = 0;
            let copied = write_guide(
                "<h1>Guide</h1>".into(),
                "# Guide".into(),
                |html, text| {
                    assert_eq!(html, "<h1>Guide</h1>");
                    assert_eq!(text.as_deref(), Some("# Guide"));
                    writes += 1;
                    result
                },
                || confirmations += 1,
            );
            assert_eq!(copied, result);
            assert_eq!(writes, 1);
            assert_eq!(confirmations, usize::from(result.is_ok()));
        }
    }

    #[test]
    fn ai_text_confirms_only_its_first_successful_copy() {
        for (ocr_text, answer, result, expected_confirmations) in [
            (" ", Some("AI read it"), Ok(()), 1),
            (" ", Some("AI read it"), Err("clipboard unavailable"), 0),
            ("OCR read it", Some("AI tidied it"), Ok(()), 0),
            (
                "OCR read it",
                Some("AI tidied it"),
                Err("clipboard unavailable"),
                0,
            ),
            ("OCR read it", None, Ok(()), 0),
        ] {
            let mut writes = 0;
            let mut confirmations = 0;
            let copied = write_tidied_text(
                ocr_text,
                answer,
                |text| {
                    assert_eq!(Some(text), answer);
                    writes += 1;
                    result
                },
                || confirmations += 1,
            );
            assert_eq!(copied, result);
            assert_eq!(writes, usize::from(answer.is_some()));
            assert_eq!(confirmations, expected_confirmations);
        }
    }

    use std::path::Path;

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an isolated X11 display"]
    fn gtk_clipboard_serves_a_picture_too_large_for_one_x11_request() {
        use std::{
            process::Command,
            time::{Duration, Instant},
        };

        const NAME: &str =
            "file_clipboard::tests::gtk_clipboard_serves_a_picture_too_large_for_one_x11_request";
        const READER: &str = "CLIPBOARD_READER_OUTPUT";

        gtk::init().expect("GTK display");
        if let Some(out) = std::env::var_os(READER) {
            let pasted = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD)
                .wait_for_contents(&gtk::gdk::Atom::intern("image/png"))
                .expect("a picture on the clipboard");
            std::fs::write(out, pasted.data()).unwrap();
            return;
        }

        let picture: Vec<u8> = (0..20 * 1024 * 1024).map(|at| (at % 251) as u8).collect();
        linux::write_image(picture.clone()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("pasted");
        let mut reader = Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", NAME])
            .env(READER, &out)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut ended = None;
        while ended.is_none() && Instant::now() < deadline {
            while gtk::events_pending() {
                gtk::main_iteration_do(false);
            }
            std::thread::sleep(Duration::from_millis(1));
            ended = reader.try_wait().unwrap();
        }
        let _ = reader.kill();
        reader.wait().unwrap();
        assert!(ended.is_some_and(|status| status.success()), "{ended:?}");
        assert!(std::fs::read(&out).unwrap() == picture);
    }

    #[test]
    fn clipboard_png_preserves_the_pixels() {
        let image = RgbaImage::from_raw(2, 1, vec![20, 30, 40, 0, 90, 80, 70, 128]).unwrap();
        let png = png_bytes(&image).unwrap();
        let decoded = image::load_from_memory_with_format(&png, image::ImageFormat::Png).unwrap();
        assert_eq!(decoded.into_rgba8(), image);
    }

    #[test]
    fn file_uris_escape_spaces_and_non_ascii_names() {
        assert_eq!(
            file_uri(Path::new("/home/me/Grab-it/originals/Login bug #2.png")),
            "file:///home/me/Grab-it/originals/Login%20bug%20%232.png"
        );
        assert_eq!(
            file_uri(Path::new("/tmp/café.mp4")),
            "file:///tmp/caf%C3%A9.mp4"
        );
    }

    #[test]
    fn linux_targets_list_each_uri() {
        let uris = vec!["file:///a.png".to_owned(), "file:///b%20c.mp4".to_owned()];
        assert_eq!(uri_list(&uris), "file:///a.png\r\nfile:///b%20c.mp4\r\n");
        assert_eq!(
            gnome_copied_files(&uris),
            "copy\nfile:///a.png\nfile:///b%20c.mp4"
        );
    }

    #[test]
    fn drop_files_is_a_wide_header_then_nul_separated_names() {
        let names: Vec<Vec<u16>> = ["C:\\a.png", "C:\\b.mp4"]
            .iter()
            .map(|name| name.encode_utf16().collect())
            .collect();
        let bytes = drop_files(&names);

        assert_eq!(
            &bytes[0..4],
            &20u32.to_le_bytes(),
            "the list starts after the header"
        );
        assert_eq!(&bytes[16..20], &1i32.to_le_bytes(), "the names are wide");
        let units: Vec<u16> = bytes[20..]
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        let expected: Vec<u16> = "C:\\a.png\0C:\\b.mp4\0\0".encode_utf16().collect();
        assert_eq!(units, expected);
    }
}
