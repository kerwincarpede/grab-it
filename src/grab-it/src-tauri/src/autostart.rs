#[cfg(any(target_os = "macos", test))]
use std::path::Path;

#[cfg(not(target_os = "linux"))]
use tauri_plugin_autostart::ManagerExt;

use crate::rt::AppHandle;

pub fn is_enabled(app: &AppHandle) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    let enabled = Ok(linux::is_enabled(&linux::entry(app)?));
    #[cfg(not(target_os = "linux"))]
    let enabled = app.autolaunch().is_enabled();
    enabled.map_err(|err: tauri_plugin_autostart::Error| {
        format!("could not read the start-up setting: {err}")
    })
}

pub fn set(app: &AppHandle, enabled: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let changed = if enabled {
        linux::enable(
            &linux::entry(app)?,
            &app.package_info().name,
            &linux::program(app)?,
        )
    } else {
        linux::disable(&[linux::entry(app)?, linux::old_entry(app)?])
    };
    #[cfg(not(target_os = "linux"))]
    let changed = if enabled {
        app.autolaunch().enable()
    } else {
        app.autolaunch().disable()
    };
    changed.map_err(|err| format!("could not change the start-up setting: {err}"))
}

pub fn repair(app: &AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    if let Err(err) = repair_entry(app) {
        eprintln!("Grab-it: could not repair starting at sign-in: {err}");
    }
}

#[cfg(target_os = "linux")]
fn repair_entry(app: &AppHandle) -> Result<(), String> {
    linux::repair(&linux::entry(app)?, &linux::program(app)?).map_err(|err| err.to_string())
}

#[cfg(target_os = "macos")]
fn repair_entry(app: &AppHandle) -> Result<(), String> {
    use tauri::Manager;

    let home = app.path().home_dir().map_err(|err| err.to_string())?;
    let agent = home
        .join("Library/LaunchAgents")
        .join(format!("{}.plist", app.package_info().name));
    let Ok(plist) = std::fs::read_to_string(agent) else {
        return Ok(());
    };
    let current = std::env::current_exe().map_err(|err| err.to_string())?;
    if !launch_agent_is_stale(&plist, &current) {
        return Ok(());
    }
    app.autolaunch().enable().map_err(|err| err.to_string())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn repair_entry(_app: &AppHandle) -> Result<(), String> {
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
fn launch_agent_is_stale(plist: &str, current: &Path) -> bool {
    let program = plist
        .split_once("<key>ProgramArguments</key>")
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(program, _)| Path::new(program));
    let translocated = current
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation");
    !translocated && program.is_some_and(|program| program.is_absolute() && !program.exists())
}

#[cfg(target_os = "linux")]
mod linux {
    use std::{
        fs, io,
        path::{Path, PathBuf},
    };

    use tauri::Manager;

    use crate::rt::AppHandle;

    pub fn entry(app: &AppHandle) -> Result<PathBuf, String> {
        let config = app
            .path()
            .config_dir()
            .map_err(|err| format!("could not find the config folder: {err}"))?;
        Ok(entry_in(&config, app))
    }

    pub fn old_entry(app: &AppHandle) -> Result<PathBuf, String> {
        let home = app
            .path()
            .home_dir()
            .map_err(|err| format!("could not find the home folder: {err}"))?;
        Ok(entry_in(&home.join(".config"), app))
    }

    fn entry_in(config: &Path, app: &AppHandle) -> PathBuf {
        config
            .join("autostart")
            .join(format!("{}.desktop", app.package_info().name))
    }

    pub fn program(app: &AppHandle) -> Result<PathBuf, String> {
        match app.env().appimage {
            Some(appimage) => Ok(appimage.into()),
            None => std::env::current_exe()
                .map_err(|err| format!("could not find Grab-it's own file: {err}")),
        }
    }

    pub fn enable(entry: &Path, name: &str, program: &Path) -> io::Result<()> {
        if let Some(folder) = entry.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(
            entry,
            format!(
                "[Desktop Entry]\nType=Application\nVersion=1.0\nName={name}\nComment={name} startup script\n{}\nStartupNotify=false\nTerminal=false\n",
                exec_line(program)
            ),
        )
    }

    pub fn disable(entries: &[PathBuf]) -> io::Result<()> {
        for entry in entries {
            match fs::remove_file(entry) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn is_enabled(entry: &Path) -> bool {
        let Ok(text) = fs::read_to_string(entry) else {
            return false;
        };
        let switched_off = text.lines().any(|line| {
            matches!(
                line.replace(' ', "").as_str(),
                "Hidden=true" | "X-GNOME-Autostart-enabled=false"
            )
        });
        !switched_off && !is_stale(&text)
    }

    pub fn repair(entry: &Path, program: &Path) -> io::Result<()> {
        let text = match fs::read_to_string(entry) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };
        if !is_stale(&text) {
            return Ok(());
        }
        let lines: Vec<String> = text
            .lines()
            .map(|line| match exec_value(line) {
                Some(_) => exec_line(program),
                None => line.to_owned(),
            })
            .collect();
        fs::write(entry, lines.join("\n") + "\n")
    }

    fn is_stale(text: &str) -> bool {
        text.lines()
            .find_map(exec_value)
            .and_then(started_program)
            .is_some_and(|program| program.is_absolute() && !program.exists())
    }

    fn exec_value(line: &str) -> Option<&str> {
        let (key, value) = line.split_once('=')?;
        (key.trim_end() == "Exec").then(|| value.trim_start())
    }

    fn exec_line(program: &Path) -> String {
        let mut quoted = String::from("\"");
        for character in program.to_string_lossy().chars() {
            match character {
                '"' | '`' | '$' | '\\' => {
                    quoted.push('\\');
                    quoted.push(character);
                }
                '%' => quoted.push_str("%%"),
                _ => quoted.push(character),
            }
        }
        quoted.push('"');
        format!("Exec={}", quoted.replace('\\', "\\\\"))
    }

    fn started_program(exec: &str) -> Option<PathBuf> {
        let exec = exec.replace("\\\\", "\\");
        let program = gtk::glib::shell_parse_argv(exec).ok()?.into_iter().next()?;
        Some(PathBuf::from(program.to_string_lossy().replace("%%", "%")))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const NAMES: [&str; 5] = [
            "Grab-it.AppImage",
            "My Apps/Grab-it 1.AppImage",
            "a \"b\" $c `d` 100%.AppImage",
            "back\\slash.AppImage",
            "Grab-it's ünï.AppImage",
        ];

        fn program(folder: &Path, name: &str) -> PathBuf {
            let program = folder.join(name);
            fs::create_dir_all(program.parent().unwrap()).unwrap();
            fs::write(&program, b"app").unwrap();
            program
        }

        fn started(entry: &Path) -> PathBuf {
            let file = gtk::glib::KeyFile::new();
            file.load_from_file(entry, gtk::glib::KeyFileFlags::NONE)
                .unwrap();
            let exec = file.string("Desktop Entry", "Exec").unwrap();
            let command = gtk::glib::shell_parse_argv(exec.as_str()).unwrap();
            assert_eq!(command.len(), 1, "{exec}");
            PathBuf::from(command[0].to_string_lossy().replace("%%", "%"))
        }

        #[test]
        fn the_desktop_starts_the_whole_path_whatever_is_in_it() {
            let dir = tempfile::tempdir().unwrap();
            let entry = dir.path().join("autostart/Grab-it.desktop");
            for name in NAMES {
                let program = program(dir.path(), name);
                enable(&entry, "Grab-it", &program).unwrap();
                assert_eq!(started(&entry), program);
                assert!(is_enabled(&entry), "{name}");
            }
        }

        #[test]
        fn the_entry_is_in_the_config_folder_the_desktop_reads() {
            let app = tauri::test::mock_builder()
                .build(tauri::test::mock_context(tauri::test::noop_assets()))
                .unwrap();
            let config = match std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from) {
                Some(config) if config.is_absolute() => config,
                _ => app.path().home_dir().unwrap().join(".config"),
            };
            let entry = entry(app.handle()).unwrap();
            assert_eq!(entry.parent(), Some(config.join("autostart").as_path()));
        }

        #[test]
        fn switching_off_removes_the_entry_of_an_earlier_version_too() {
            let dir = tempfile::tempdir().unwrap();
            let program = program(dir.path(), "Grab-it");
            let entries =
                ["xdg", ".config"].map(|config| dir.path().join(config).join("a.desktop"));
            for entry in &entries {
                enable(entry, "Grab-it", &program).unwrap();
            }
            disable(&entries).unwrap();
            assert!(entries.iter().all(|entry| !entry.exists()));
            disable(&entries).unwrap();
        }

        #[test]
        fn an_unquoted_or_moved_entry_is_off_until_it_is_repaired() {
            let dir = tempfile::tempdir().unwrap();
            let entry = dir.path().join("Grab-it.desktop");
            let program = program(dir.path(), "My Apps/Grab-it.AppImage");
            let gone = dir.path().join("Downloads/Grab-it.AppImage");
            for exec in [program.display().to_string(), gone.display().to_string()] {
                fs::write(
                    &entry,
                    format!("[Desktop Entry]\nName=Grab-it\nExec={exec} \nX-Mine=kept"),
                )
                .unwrap();
                assert!(!is_enabled(&entry));
                repair(&entry, &program).unwrap();
                assert!(is_enabled(&entry));
                assert_eq!(started(&entry), program);
                assert!(fs::read_to_string(&entry).unwrap().contains("X-Mine=kept"));
            }
        }

        #[test]
        fn repairing_leaves_working_and_missing_entries_alone() {
            let dir = tempfile::tempdir().unwrap();
            let entry = dir.path().join("Grab-it.desktop");
            let other = program(dir.path(), "other");
            repair(&entry, &other).unwrap();
            assert!(!entry.exists());
            assert!(!is_enabled(&entry));
            for exec in [
                program(dir.path(), "Grab-it").display().to_string(),
                "grab-it --open".into(),
            ] {
                let text = format!("[Desktop Entry]\nExec={exec}\n");
                fs::write(&entry, &text).unwrap();
                repair(&entry, &other).unwrap();
                assert_eq!(fs::read_to_string(&entry).unwrap(), text);
                assert!(is_enabled(&entry));
            }
            fs::write(&entry, "[Desktop Entry]\nExec=grab-it\nHidden=true\n").unwrap();
            assert!(!is_enabled(&entry));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_agent_is_stale_only_when_its_app_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let here = dir.path().join("Grab-it.app");
        std::fs::write(&here, b"app").unwrap();
        let agent = |program: &Path| {
            format!(
                "<key>Label</key>\n<string>Grab-it</string>\n<key>ProgramArguments</key>\n<array><string>{}</string></array>",
                program.display()
            )
        };
        assert!(!launch_agent_is_stale(&agent(&here), &here));
        let gone = agent(&dir.path().join("Downloads/Grab-it.app"));
        assert!(launch_agent_is_stale(&gone, &here));
        assert!(!launch_agent_is_stale(
            &gone,
            Path::new("/private/var/folders/x/AppTranslocation/y/d/Grab-it.app")
        ));
        assert!(!launch_agent_is_stale("<plist/>", &here));
    }
}
