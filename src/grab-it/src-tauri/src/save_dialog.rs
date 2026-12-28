use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use serde::Deserialize;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::rt::WebviewWindow;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
pub struct SaveFormat {
    pub name: String,
    pub extensions: Vec<String>,
}

impl SaveFormat {
    fn names(&self, path: &Path) -> bool {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        self.extensions
            .iter()
            .any(|extension| name.ends_with(&format!(".{}", extension.to_lowercase())))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveDialog {
    pub title: Option<String>,
    pub default_path: PathBuf,
    pub filters: Vec<SaveFormat>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Picked {
    path: PathBuf,
    format: Option<usize>,
}

fn with_ending(picked: &Picked, formats: &[SaveFormat]) -> PathBuf {
    let ending = |index: usize| {
        formats
            .get(index)
            .and_then(|format| format.extensions.first())
    };
    let path = &picked.path;
    match formats.iter().position(|format| format.names(path)) {
        Some(0) => match picked.format.filter(|chosen| *chosen != 0).and_then(ending) {
            Some(extension) => path.with_extension(extension),
            None => path.clone(),
        },
        Some(_) => path.clone(),
        None => match ending(picked.format.unwrap_or(0)) {
            Some(extension) => {
                let mut name = OsString::from(path);
                name.push(".");
                name.push(extension);
                name.into()
            }
            None => path.clone(),
        },
    }
}

fn choose(
    options: &SaveDialog,
    mut ask: impl FnMut(&Path) -> Result<Option<Picked>, String>,
    mut may_replace: impl FnMut(&Path) -> bool,
) -> Result<Option<PathBuf>, String> {
    let mut suggested = options.default_path.clone();
    loop {
        let Some(picked) = ask(&suggested)? else {
            return Ok(None);
        };
        let target = with_ending(&picked, &options.filters);
        if target == picked.path || !target.exists() || may_replace(&target) {
            return Ok(Some(target));
        }
        suggested = target;
    }
}

#[tauri::command(async)]
#[specta::specta]
pub fn choose_export_file(
    options: SaveDialog,
    window: WebviewWindow,
) -> Result<Option<PathBuf>, String> {
    choose(
        &options,
        |suggested| ask_where(&window, &options, suggested),
        |target| confirm_replace(&window, target),
    )
}

fn confirm_replace(window: &WebviewWindow, target: &Path) -> bool {
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    window
        .dialog()
        .message(format!(
            "“{name}” already exists. Replacing it overwrites what is in it."
        ))
        .title("Replace this file?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Replace".into(),
            "Cancel".into(),
        ))
        .parent(window)
        .blocking_show()
}

#[cfg(not(target_os = "linux"))]
fn ask_where(
    window: &WebviewWindow,
    options: &SaveDialog,
    suggested: &Path,
) -> Result<Option<Picked>, String> {
    let mut dialog = window.dialog().file().set_parent(window);
    if let Some(title) = &options.title {
        dialog = dialog.set_title(title);
    }
    if let Some(folder) = suggested.parent() {
        dialog = dialog.set_directory(folder);
    }
    if let Some(name) = suggested.file_name() {
        dialog = dialog.set_file_name(name.to_string_lossy());
    }
    for format in &options.filters {
        let extensions: Vec<&str> = format.extensions.iter().map(String::as_str).collect();
        dialog = dialog.add_filter(&format.name, &extensions);
    }
    let Some(chosen) = dialog.blocking_save_file() else {
        return Ok(None);
    };
    let path = chosen.into_path().map_err(|err| err.to_string())?;
    Ok(Some(Picked { path, format: None }))
}

#[cfg(target_os = "linux")]
fn ask_where(
    window: &WebviewWindow,
    options: &SaveDialog,
    suggested: &Path,
) -> Result<Option<Picked>, String> {
    use gtk::prelude::Cast;

    let (send, receive) = std::sync::mpsc::channel();
    let options = options.clone();
    let suggested = suggested.to_path_buf();
    let caller = window.clone();
    window
        .run_on_main_thread(move || {
            let parent = caller.gtk_window().ok().map(|parent| parent.upcast());
            linux::open(parent.as_ref(), &options, &suggested, move |picked| {
                let _ = send.send(picked);
            });
        })
        .map_err(|err| err.to_string())?;
    receive
        .recv()
        .map_err(|_| "the save dialog closed without an answer".to_owned())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        cell::{Cell, RefCell},
        path::Path,
        rc::Rc,
        time::Duration,
    };

    use gtk::prelude::*;

    use super::{Picked, SaveDialog, with_ending};

    const FORMAT_CHECK: Duration = Duration::from_millis(50);

    pub fn open(
        parent: Option<&gtk::Window>,
        options: &SaveDialog,
        suggested: &Path,
        answered: impl FnOnce(Option<Picked>) + 'static,
    ) {
        let own_group = parent.filter(|parent| !parent.has_group()).map(|parent| {
            let group = gtk::WindowGroup::new();
            group.add_window(parent);
            (group, parent.clone())
        });
        let dialog = gtk::FileChooserNative::new(
            Some(options.title.as_deref().unwrap_or("Save File")),
            parent,
            gtk::FileChooserAction::Save,
            None,
            None,
        );
        dialog.set_modal(true);
        dialog.set_do_overwrite_confirmation(true);
        let filters: Vec<gtk::FileFilter> = options
            .filters
            .iter()
            .map(|format| {
                let filter = gtk::FileFilter::new();
                filter.set_name(Some(&format.name));
                for extension in &format.extensions {
                    filter.add_pattern(&format!("*.{extension}"));
                }
                dialog.add_filter(filter.clone());
                filter
            })
            .collect();
        if let Some(folder) = suggested.parent() {
            dialog.set_current_folder(folder);
        }
        if let Some(name) = suggested.file_name() {
            dialog.set_current_name(&name.to_string_lossy());
        }
        if let Some(filter) = options
            .filters
            .iter()
            .position(|format| format.names(suggested))
            .and_then(|index| filters.get(index))
        {
            dialog.set_filter(filter);
        }

        let chosen = move |dialog: &gtk::FileChooserNative| {
            dialog
                .filter()
                .and_then(|filter| filters.iter().position(|known| *known == filter))
        };
        let formats = options.filters.clone();
        let format_of = chosen.clone();
        let last = Cell::new(format_of(&dialog));
        let watched = dialog.downgrade();
        gtk::glib::timeout_add_local(FORMAT_CHECK, move || {
            let Some(dialog) = watched.upgrade().filter(|dialog| dialog.is_visible()) else {
                return gtk::glib::ControlFlow::Break;
            };
            let format = format_of(&dialog);
            if format != last.replace(format)
                && let (Some(format), Some(name)) = (format, dialog.current_name())
                && !name.is_empty()
            {
                dialog.set_current_name(&renamed(Path::new(name.as_str()), format, &formats));
            }
            gtk::glib::ControlFlow::Continue
        });

        let shown = Rc::new(RefCell::new(Some(dialog.clone())));
        let answered = RefCell::new(Some(answered));
        dialog.connect_response(move |dialog, response| {
            let picked = (response == gtk::ResponseType::Accept)
                .then(|| dialog.filename())
                .flatten()
                .map(|path| Picked {
                    path,
                    format: chosen(dialog),
                });
            if let Some(answered) = answered.borrow_mut().take() {
                answered(picked);
            }
            if let Some(dialog) = shown.borrow_mut().take() {
                dialog.destroy();
            }
            if let Some((group, parent)) = &own_group {
                group.remove_window(parent);
            }
        });
        dialog.show();
    }

    fn renamed(name: &Path, format: usize, formats: &[super::SaveFormat]) -> String {
        let known = formats.iter().any(|format| format.names(name));
        let stem = if known {
            name.with_extension("")
        } else {
            name.to_path_buf()
        };
        with_ending(
            &Picked {
                path: stem,
                format: Some(format),
            },
            formats,
        )
        .to_string_lossy()
        .into_owned()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::save_dialog::tests::images;

        #[test]
        fn picking_a_format_renames_the_file() {
            let rename = |name: &str, format| renamed(Path::new(name), format, &images());
            assert_eq!(rename("a annotated.png", 1), "a annotated.jpg");
            assert_eq!(rename("a annotated.jpg", 2), "a annotated.pdf");
            assert_eq!(rename("a annotated.pdf", 0), "a annotated.png");
            assert_eq!(rename("v1.2 login", 1), "v1.2 login.jpg");
        }

        #[test]
        #[ignore = "requires an isolated X11 display and xdotool"]
        fn gtk_save_dialog_takes_the_chosen_format() {
            gtk::init().expect("GTK display");
            let dir = tempfile::tempdir().unwrap();
            let options = SaveDialog {
                title: Some("Save fixture".into()),
                default_path: dir.path().join("login bug.png"),
                filters: images(),
            };
            let main_loop = gtk::glib::MainLoop::new(None, false);
            let picked = Rc::new(RefCell::new(None));
            let (result, done) = (picked.clone(), main_loop.clone());
            let editor = gtk::Window::new(gtk::WindowType::Toplevel);
            let other = gtk::Window::new(gtk::WindowType::Toplevel);
            editor.show();
            other.show();
            open(
                Some(&editor),
                &options,
                &options.default_path,
                move |answer| {
                    *result.borrow_mut() = answer;
                    done.quit();
                },
            );
            let find_combo = || {
                fn combo(widget: &gtk::Widget) -> Option<gtk::ComboBox> {
                    if let Some(combo) = widget.downcast_ref::<gtk::ComboBox>()
                        && combo.is_visible()
                        && combo
                            .model()
                            .is_some_and(|model| model.iter_n_children(None) == 3)
                    {
                        return Some(combo.clone());
                    }
                    let mut found = None;
                    widget.downcast_ref::<gtk::Container>()?.forall(|child| {
                        if found.is_none() {
                            found = combo(child);
                        }
                    });
                    found
                }
                gtk::Window::list_toplevels().iter().find_map(combo)
            };
            let find_dialog = || {
                gtk::Window::list_toplevels()
                    .into_iter()
                    .find_map(|window| window.downcast::<gtk::FileChooserDialog>().ok())
            };
            let (parent, seen) = (editor.clone(), Rc::new(Cell::new(None)));
            let saw = seen.clone();
            gtk::glib::timeout_add_local_once(Duration::from_millis(800), move || {
                let dialog = find_dialog().expect("the save dialog");
                saw.set(Some((
                    dialog.transient_for().as_ref() == Some(&parent),
                    dialog.is_modal(),
                    parent
                        .group()
                        .and_then(|group| group.current_grab())
                        .is_some(),
                    other
                        .group()
                        .and_then(|group| group.current_grab())
                        .is_some(),
                )));
                find_combo()
                    .expect("the dialog lists the formats")
                    .set_active(Some(1));
            });
            let keys = std::process::Command::new("sh")
                .args(["-c", "sleep 2; xdotool key Return"])
                .spawn()
                .expect("xdotool");
            let deadline = main_loop.clone();
            gtk::glib::timeout_add_local_once(Duration::from_secs(8), move || deadline.quit());
            main_loop.run();
            assert!({ keys }.wait().unwrap().success());
            assert_eq!(seen.get(), Some((true, true, true, false)));
            assert!(!editor.has_group());
            assert_eq!(
                picked.borrow().clone(),
                Some(Picked {
                    path: dir.path().join("login bug.jpg"),
                    format: Some(1),
                })
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn images() -> Vec<SaveFormat> {
        [
            ("PNG image", &["png"][..]),
            ("JPEG image", &["jpg", "jpeg"]),
            ("PDF document", &["pdf"]),
        ]
        .into_iter()
        .map(|(name, extensions)| SaveFormat {
            name: name.into(),
            extensions: extensions.iter().map(ToString::to_string).collect(),
        })
        .collect()
    }

    fn ended(path: &str, format: Option<usize>) -> PathBuf {
        let path = path.into();
        with_ending(&Picked { path, format }, &images())
    }

    #[test]
    fn a_name_keeps_a_known_ending_and_gets_a_missing_one() {
        for (typed, format, target) in [
            ("/d/login bug", None, "/d/login bug.png"),
            ("/d/login bug", Some(2), "/d/login bug.pdf"),
            ("/d/v1.2", Some(1), "/d/v1.2.jpg"),
            ("/d/Login.JPEG", None, "/d/Login.JPEG"),
            ("/d/login.jpg", Some(0), "/d/login.jpg"),
            ("/d/login.png", Some(0), "/d/login.png"),
            ("/d/login.png", Some(2), "/d/login.pdf"),
            ("/d/.pdf", None, "/d/.pdf"),
        ] {
            assert_eq!(ended(typed, format), Path::new(target), "{typed}");
        }
        let any = Picked {
            path: "/d/notes".into(),
            format: None,
        };
        assert_eq!(with_ending(&any, &[]), Path::new("/d/notes"));
    }

    #[test]
    fn a_completed_name_never_replaces_a_file_without_asking() {
        let dir = tempfile::tempdir().unwrap();
        let taken = dir.path().join("login bug.png");
        std::fs::write(&taken, b"first").unwrap();
        let options = SaveDialog {
            title: None,
            default_path: dir.path().join("shot annotated.png"),
            filters: images(),
        };
        let typed = |name: &str| {
            Ok(Some(Picked {
                path: dir.path().join(name),
                format: None,
            }))
        };

        let mut suggestions = Vec::new();
        let mut asked = Vec::new();
        let chosen = choose(
            &options,
            |suggested| {
                suggestions.push(suggested.to_path_buf());
                typed(if suggestions.len() == 1 {
                    "login bug"
                } else {
                    "login bug 2"
                })
            },
            |target| {
                asked.push(target.to_path_buf());
                false
            },
        );
        assert_eq!(chosen, Ok(Some(dir.path().join("login bug 2.png"))));
        assert_eq!(asked, std::slice::from_ref(&taken));
        assert_eq!(suggestions, [options.default_path.clone(), taken.clone()]);

        let replaced = choose(&options, |_| typed("login bug"), |_| true);
        assert_eq!(replaced, Ok(Some(taken)));
        let confirmed_by_the_dialog = choose(
            &options,
            |_| typed("login bug.png"),
            |_| panic!("the dialog already asked"),
        );
        assert_eq!(
            confirmed_by_the_dialog,
            Ok(Some(dir.path().join("login bug.png")))
        );
        assert_eq!(choose(&options, |_| Ok(None), |_| true), Ok(None));
    }
}
