# Settings

What Grab-it remembers and where: `settings.json`, the API key, hotkeys, start at sign-in, the macOS permissions and Welcome, appearance, and how long items are kept.

## Files

Rust paths are under `src/grab-it/src-tauri/src/`, TypeScript paths under `src/grab-it/src/`.

| Path | Owns |
| --- | --- |
| `settings.rs` | `Settings`, its defaults, lenient loading, saving, `SettingsStore` and its setters |
| `commands.rs` | The settings commands, and what each applies at once (zoom, Dock icon, hotkeys, rescans) |
| `keychain.rs` | The AI endpoint's key in the system's credential store |
| `autostart.rs` | Start at sign-in: the switch, and repairing an entry whose app has moved |
| `hotkeys.rs`, `x11_hotkeys.rs`, `settings/accelerator.ts`, `settings/HotkeysSection.tsx` | Defaults, checks and registration of shortcuts; recording them from the keyboard |
| `desktop_keys.rs`, `app/HotkeyProblems.tsx` | Wayland: comparing the keys the desktop kept with the ones in Settings; the warnings on the hotkeys page and in Welcome |
| `printscreen.rs`, `app/PrintScreenNotice.tsx` | The clash with Snipping Tool on Windows |
| `permissions.rs`, `welcome/PermissionsPage.tsx` | The macOS permissions |
| `storage.rs`, `settings/StorageSection.tsx` | Retention and cleanup |
| `settings/SettingsWindow.tsx`, `settings/api.ts` | The settings pages, and the TypeScript types and command wrappers |
| `app/AppWindow.tsx`, `app/SettingsDialog.tsx`, `app/Dialog.tsx` | The main window, in which Settings is a dialog over the Library |
| `welcome/WelcomeWindow.tsx` | The first-run pages |

## `settings.json`

It is in the app data directory:

- Linux: `~/.local/share/com.kerwincarpede.grabit/`
- macOS: `~/Library/Application Support/com.kerwincarpede.grabit/`
- Windows: `%APPDATA%\com.kerwincarpede.grabit\`

### Loading and saving

- `SettingsStore` is one mutex. Each setter writes the new file first and changes the state in memory only if that worked. The file is written beside itself and renamed, so a crash never leaves half a file.
- A missing key takes its default, and an unknown one is ignored, and lost at the next save.
- `editor`, `appearance`, `recording`, `retention`, `permissions`, `updateChannel`, `copySoundVolume` and the AI `provider` are read value by value, so a bad one costs only itself. **Any other field with the wrong type or an unknown enum value fails the whole file.** Read a new section the same lenient way (`from_stored`), because an older build may meet a newer build's value.
- When the whole file cannot be read, Grab-it runs on defaults and leaves the file alone. The next change overwrites it.
- A missing file means a first run (`is_first_run`). `finish_first_run` writes the file and turns on the notice about AI descriptions.

### Adding a setting

Change `Settings` with its default, `StoredSettings` with `merge_onto`, and `SettingsOnDisk`. The last one lists every field, so a setting left out there works until the next restart. Then add the setter and command, run `npm run bindings`, and update `settings/api.ts`. The compatibility rules are in [saved-data.md](../standards/saved-data.md).

- `set_preferences` takes `ai`, `regionToolbar` and `toolbarTick` as optional and keeps the current value when one is absent. A page that does not know a field therefore cannot reset it. `notice_pending` is the backend's: a page cannot set it.
- `set_editor_preferences` never changes the automatic backdrop, the pointer switch, the backdrop presets, the favourite colours or the editor's window size. Each has its own command, because several editors save at the same time.

### Values with a story

| Key | Note |
| --- | --- |
| `saveFolder` | Defaults to `Grab-it` in the Pictures folder. Changing it creates and rescans the new folder; existing captures are not moved. |
| `saveLayout` | `byMonth` and `includeAppName`, both off. They affect later saves only; see [capture.md](capture.md#files-on-disk). |
| `lastExportFolder` | Where export dialogs open. Falls back to `saveFolder`. |
| `scrollByHand` | Written when the user chooses in the scrolling guide. It is not in `Settings` as the pages see it, and has no control. |
| `agentAccess` | Off by default, and read on every request, so turning it off takes effect at once; see [ai.md](ai.md). |
| `updateChannel` | An unknown value counts as Stable. It cannot change while an update is installing; see [releases](../releases.md). |

### The API key

- The key is in the system's credential store. It stays in `settings.json` only when no store works, and moves to the store at the next start that finds one. A key in the file wins over one already in the store.
- The key belongs to its endpoint. The account name holds a hash of the address, so that a new endpoint cannot read the old one's key.
- A new key goes into the unused one of two slots, and `aiKeySlot` in `settings.json` says which is current. The rename of the file therefore changes the endpoint and the key together, and a failed save leaves the old pair working.
- A keychain can be locked, or not running yet, when Grab-it starts. `load_api_key` then notes `key_missed_at` rather than taking the key as gone. The AI page reads it again with `reload_api_key`, and so does an AI job for an endpoint, at most once in five minutes so that a refused unlock prompt does not return at once. The read happens outside the settings lock, because the system may show a prompt.
- Every failure counts as locked on macOS, which always has a keychain. The Linux and Windows stores say so themselves (`NoStorageAccess`).
- A page sends `ai` to `set_preferences` only when an AI setting changes. Otherwise one that loaded before the key was read would clear it.
- Clearing the key deletes it from the store first. If the store refuses, the save fails, rather than claim a key is gone that is not.
- Tests use `MemoryKeyStore`. Never touch the real store in a test.

## Hotkeys

- `Hotkeys::validated` refuses an invalid, repeated or empty shortcut. Only Record and scrolling capture, which are empty by default, and the two shortcuts for a running recording may be empty.
- A global shortcut takes its keys from every app, so a new one needs `Ctrl`, `Alt` or `Super`/`⌘`, unless it is PrintScreen, Pause, ScrollLock or a function key. Insert is refused, because it switches overtyping and `Shift+Insert` pastes. `refuse_new_typing_keys` looks only at shortcuts that changed, so an old one saved without a modifier keeps working and does not block other changes.
- Earlier versions saved Backspace or Delete when someone tried to clear a field. `without_erase_keys` puts those back to the default when the file is read, unless another shortcut already uses it.
- `apply` unregisters everything, then registers each shortcut on its own, so one that another app holds gives a warning and does not cost the others. `effective_hotkeys` and `effective-hotkeys-changed` report only those that were registered, and the tray and overlay show those.
- **X11 shortcuts are held by `x11_hotkeys.rs`, not by the plugin.** The `global-hotkey` crate never flushes when it lets go of a key, so `Esc` stayed taken in every app after a scrolling capture, and it looks for presses only every 50 ms. `Grabs` waits for the server on its own connection and answers a press at once. A release is followed by a round trip, so the key is free when the call returns. Windows, macOS and Wayland are unchanged.
- `hotkey_problems` keeps the warnings of the last `apply`, including the one at start. The hotkeys page and Welcome show them, and **Save hotkeys** then works without a change, to try again.
- Pause and Stop for a recording are registered only while a session exists (`hold_recording`, `release_recording`), so their keys are free the rest of the time. Outside a recording `apply` registers and lets go of them once, only to learn whether another app holds them. A settings file from before they existed gets the defaults, unless another shortcut uses those keys, which leaves them empty.
- On X11 the hotkey library sends a release only along with its next request that wants an answer, so the last key let go of would stay taken. `let_go` therefore releases it twice.
- A warning says in plain words that another app uses the keys, or that the keyboard lacks the key (`NO_SUCH_KEY`), which a Mac also answers for F21 to F24. The system's own error goes to the log.
- While a shortcut field has focus, all shortcuts are unregistered, because the system would swallow the keys the user wants to record. They come back when focus leaves the fields, and also when the main window is destroyed, which sends no blur.
- A saved shortcut names a key as its platform looks it up, so `acceleratorFromEvent` names the pressed key in the same way:
  - **macOS** registers places on the keyboard, so the name is the US letter of the place (`code`).
  - **Windows** registers virtual keys, which `keyCode` holds. On a German keyboard `ö` is therefore shown as a backquote.
  - **Linux**, on X11 and in the portal, looks for the key that types the character, so the name is that character (`key`). A key with no such name, such as `ö`, is refused, because the name of its place belongs to another key. Letters of another script take the Latin letter of their place.
- On X11 `keys_for` holds the key that types the character in the layout in use, and looks again when the layout changes. It also holds the first key that types it in any layout, which was the only one earlier versions held, so that a saved shortcut keeps its key. Where two shortcuts meet on one key, the one whose character it types now wins. With no Latin layout at all, a letter is found by its place, and so are F13 to F24, which most layouts give other symbols, such as `XF86Tools`.
- WebKitGTK sends Super as a key (`OSLeft`) but never sets `metaKey`, so the field notes when it goes down and up, and forgets it when focus leaves.
- WebView2 sends no `keydown` for PrintScreen. The field takes it from `keyup`, unless it saw a `keydown` for the same press.
- **Wayland**: the GlobalShortcuts portal binds the shortcuts, with ours as suggestions, and the user confirms them in the desktop. A desktop takes a suggestion only for a shortcut it has not seen before, so a later change in Settings never reaches it, not even after a restart. The ids in `portal.rs`, such as `capture-region`, are what the desktop stores the user's choice under, so do not rename them. The portal wants xkb key names, such as `comma` and `Page_Up`, which `keysym` supplies.
- **What the desktop kept** is the portal's `trigger_description`, text meant for people: `Press <Control><Alt>Print` on GNOME, `Ctrl+Alt+Print` on KDE. `desktop_keys::review` reads both, compares them with Settings, and runs again after every `ShortcutsChanged` and every save. Text it cannot read, such as KDE's translated key names, is never called a difference; a save then says that the desktop has its own list.
  - GNOME leaves `trigger_description` out for a shortcut without keys, and ashpd then refuses the whole answer. `bind` in `portal.rs` therefore reads the answers itself.
  - GNOME reports a key as bound although the shell holds it. `held_by_desktop` reads the shell's and window manager's own shortcuts from GSettings. Such a key is not shown as ours.
  - KDE answers 1 when its question is cancelled, and never asks again. From then on it lists every shortcut with no keys. GNOME answers 2 and asks again at the next start. In both cases the session stays open, so keys set later in the desktop's settings work at once.
- The global `Esc` that scrolling capture holds is in [capture.md](capture.md#scrolling-capture).

### PrintScreen on Windows

Windows 11 opens Snipping Tool on PrintScreen by default, which takes the key from Grab-it.

- `printscreen_conflict` reads `PrintScreenKeyForSnippingEnabled` under `HKCU\Control Panel\Keyboard`. A missing value means on from build 22000 and off before it. Only a bare PrintScreen clashes; combinations never do.
- The hotkeys pages ask when they open, after a change and when the window gets focus again, as it does on coming back from Windows Settings. Nothing polls.
- **Change the value only when the user clicks the button.** `printscreen_fix` sets it to 0 and broadcasts `WM_SETTINGCHANGE`, waiting at most 2 s for each window, so that a hung app does not hold up the page.

## Start at sign-in

The system keeps this as a launch agent on macOS, a registry entry on Windows and an autostart file on Linux. Grab-it asks the system each time and stores nothing, because the user can change it there. The switch is hidden when the answer is unknown.

- On Linux, `autostart.rs` writes the file itself. The autostart plugin leaves the path unquoted, so the desktop cut an AppImage's path at the first space. It also always uses `~/.config/autostart`, while the desktop reads `$XDG_CONFIG_HOME/autostart` when that is set. Turning the switch off removes the file from both, because earlier versions wrote to the first.
- `repair` runs at start and points the entry at this copy when the file it names is gone, on Linux and macOS. It changes nothing when that file still exists, so a second copy does not take over. Debug builds skip it, and so does a Mac app that macOS runs from a temporary place (`AppTranslocation`).
- On Linux the switch is on only if the entry names something that exists and the desktop has not turned it off.

## macOS permissions

| Permission | For |
| --- | --- |
| Screen Recording | Everything. Without it macOS gives only the wallpaper, not an error. |
| Input Monitoring | Clicks and keys in recordings; step capture |
| Microphone, Camera | Recordings |
| Accessibility | Scrolling for the user in a scrolling capture. Asked for there, not in Welcome. |

- Allow all (`request_all`) asks for the microphone and camera first and waits up to 120 s for each. It then asks for Screen Recording and Input Monitoring together, because both take effect only after a restart and macOS may quit Grab-it from its own prompt.
- `permissions.resume` is saved before the first prompt, so that a restart in the middle continues on the same page. `permission_finish` clears it.
- No API tells "never asked" from "refused" for Screen Recording and Input Monitoring, so `permissions.asked` remembers it.
- At start, Welcome opens again only when Screen Recording is off or `resume` is set. A user may refuse the other permissions for good.
- `prime_capture` reads one pixel once Screen Recording is on. It brings up the alert that macOS 15 and later show about apps that bypass the system's window picker, here rather than over the first capture.
- The `ensure_*` functions check again when a feature needs a permission. Do not call `ensure_microphone` on the main thread, because it waits for the answer.
- Other systems report every permission as allowed, and Welcome leaves the page out.

Welcome also opens on the first run, because a tray app otherwise shows nothing when it starts.

## Windows and appearance

- Settings and Welcome have no windows of their own. `windows::show_main` opens the main window on `#/app/<view>`, or sends `main-navigate` when it is already open.
- `app/Dialog.tsx` is every dialog, in all windows. `isolate.ts` keeps the open ones in a stack: only the top one takes `Esc` and `Tab`, and everything that does not hold it is `inert`, which `aria-modal` alone does not do. It looks again on every render, as the page behind can gain elements.
- When a control in a dialog is turned off or goes while it has the focus, the browser drops the focus. `Tab` then goes on from where it was.
- A shortcut field lets `⌥ Tab` through as it does `Tab`, because without **Keyboard navigation** macOS reaches buttons only that way.
- `textScale` (85 to 130, default 110) zooms the whole main window and `hubScale` the hub. The slider saves when it is released, because zooming moves the slider under the pointer. `apply_zoom` animates, and a newer change replaces a running one.
- The Settings dialog saves one change at a time, each merged onto the latest settings, so quick changes never undo one another. Controls stay enabled while a save runs, because disabling the focused one drops the keyboard focus.
- `appearance-changed` tells an open Settings page about a size changed with the keyboard.
- `settings-changed` tells an open Settings page to read everything again, and the setup toolbar on each display to read the recording options again. `set_recording` sends it, because both save the same settings, and so does a key read late.
- `popupSeconds` is at most 60, and 0 keeps the Quick Access card until it is closed.
- `showInDock` switches the activation policy. The policy is also set first at start-up, before any window exists.

## Storage and cleanup

What cleanup removes and protects is in [library.md](library.md#cleanup). The settings side:

- `retention` holds days for images, GIFs and videos, each empty for ever, and whether to use the Trash or delete. Nothing is removed by default.
- **Zero days means everything is due.** `set_retention` refuses it and loading a file reads it as "for ever". Only **Purge now** may pass it, to `library_clean_up`, and it is never saved.
- `library_storage` and `library_clean_up` accept a `Retention` that has not been saved, so that a dialog can show and do what the user is choosing.
- If an item's main file cannot be removed, the item stays. A sidecar that cannot be removed is only logged. Thumbnails are deleted even when the rest goes to the Trash.
- `cleanup-done` is sent after every run that started, including one that failed, or the dialog waits for ever. `library-cleaned` is sent only by automatic runs.
