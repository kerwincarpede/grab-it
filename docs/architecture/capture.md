# Capture

How a capture starts, reads the screen, lets the user select, and is saved: the tray and hub, the overlay and its toolbar, scrolling and step capture, the Quick Access card, pins and the clipboard. Editing a capture is in [image-editor.md](image-editor.md), and recording, which shares the overlay, is in [recording.md](recording.md).

## Files

Rust paths are under `src/grab-it/src-tauri/src/`, TypeScript paths under `src/grab-it/src/`.

| Path | Owns |
| --- | --- |
| `lib.rs`, `rt.rs`, `cli.rs` | Start-up order, managed state, command registration, the runtime aliases, `--open` targets and subcommands |
| `actions.rs` | `Action`, `dispatch`, and what happens after a capture (`finish`, `finish_text`, `finish_colour`, `report_failure`) |
| `capture.rs`, `media.rs` | Cropping, stitching monitors, PNG and `meta.json`; file names and folders (`SaveDestination`) |
| `screen.rs` | Monitors, windows, the foreground app, hit tests and still reads of the screen |
| `screencapturekit.rs`, `x11_shm.rs`, `freeze.rs` | The fast screen readers for macOS, X11 and Windows |
| `x11_windows.rs` | X11: which windows are on screen, their frames, and an image of one with its frame |
| `x11_focus.rs` | X11: gives the overlay the keyboard after a global shortcut |
| `portal.rs` | Wayland: the Screenshot, colour picker and GlobalShortcuts portals |
| `pointer.rs` | Reading, placing and drawing the mouse pointer |
| `overlay.rs`, `overlay/RegionOverlay.tsx` | The selection session, its windows and its page |
| `overlay/chooser.tsx`, `ChooserToolbar.tsx`, `geometry.ts`, `Loupe.tsx` | The toolbar, selection geometry, and the loupe the image editor also uses |
| `scroll.rs`, `stitch.rs`, `scroll_bar.rs`, `overlay/ScrollGuide.tsx`, `scrollbar/` | Scrolling capture: the session, joining frames, its bar, its guide |
| `steps.rs`, `guide_export.rs`, `guide/` | Step capture, guide files and export |
| `steps_bar.rs`, `timer_bar.rs`, `stepsbar/`, `timerbar/` | The step capture and timed capture pills; `open_pill` also makes the scrolling bar |
| `quick.rs`, `quick/`; `pin.rs`, `pin/` | The Quick Access card; pinned captures |
| `tray.rs`, `hub.rs`, `hub/` | The tray icon and menu; the small window a tray click opens |
| `panel.rs`, `windows.rs` | macOS windows that take keys without activating the app; opening the main, editor and guide windows |
| `closing.rs`, `app/closing.ts` | Asking every window to save what is being typed, before Grab-it ends |
| `web_process.rs` | Linux: what happens to a window whose page process ends |
| `log.rs` | The `eprintln!` the whole crate uses |
| `file_clipboard.rs`, `clipboard_sound.rs` | Every clipboard write, and the sound that confirms it |
| `feedback.rs` | The prefilled issue form that Send feedback opens. Its `version` and `os` query keys must match the field ids in `.github/ISSUE_TEMPLATE/` |

`routes.ts` maps the page's hash to a window (`#/overlay`, `#/quick`, `#/pin`).

## Rules for every window

- **Never create a window on the main thread inside a synchronous command or an event callback.** WebView2 needs that thread to finish the window, so Windows deadlocks. Use an `async fn` command, `#[tauri::command(async)]` or a new thread, as `report_failure`, `open_target` and `second_launch` do.
- Do not hold a state lock across a window call. Many of them wait for the main thread, which may be waiting for the same lock.
- Call `.e2e_browser_args()` on every `WebviewWindowBuilder`. WebView2 requires the same browser arguments for every webview in a process, and the end-to-end build passes extra ones.
- See-through pages pin `color-scheme: light`. A dark scheme makes the browser paint a background behind the root.
- Use the aliases in `rt.rs` (`AppHandle`, `WebviewWindow`) rather than Tauri's own. Tests swap in the mock runtime through them.
- A command that returns or takes raw bytes goes in `byte_commands!` in `lib.rs`, outside the generated bindings, and the page calls it with `invoke`. Any other command goes in `specta_builder`; run `npm run bindings` afterwards.
- A new window label must be added to `src-tauri/capabilities/`, or its page cannot listen for events or be dragged.
- The single-instance plugin is registered first. `cli::run_command` runs before the app is built, so subcommands never reach it. A second launch passes its arguments to the running copy, and without `--open` it shows the Library. The running copy resolves a file against the folder the launch came from. The second launch has already reported a wrong target or missing file, because only it has the caller's terminal.
- An AppImage runs in its own mount, so `cli::caller_dir` reads the caller's folder from `OWD`. The plugin sends the working directory, so `enter_caller_dir` moves there until the app is built. It moves back because the bundled WebKit finds its helpers relative to the mount.
- On macOS, opening the app again (`RunEvent::Reopen`) always shows the Grab-it window. macOS counts pins and editors as visible windows, so its `has_visible_windows` says nothing about ours.
- Closing the last window does not quit, because Grab-it lives in the tray. Only an exit with a code does.
- **The crate has its own `eprintln!`** (`log.rs`), which hides the standard one in every module. The standard one panics when nobody can read the output, as after the terminal that started Grab-it has closed, and a panic ends a release build. `clippy.toml` refuses the standard macros.
- On Linux a window outlives its page's process, which the system may end when memory runs out. Nobody then answers the close request, so the window could not be closed. `web_process.rs` loads the page again, or closes the window if the page ends twice within 30 s. An overlay is closed instead, because its page is used only once, and a capture under way ends with a message. On macOS Tauri loads the page again by itself.

### Saving before Grab-it ends

- Exiting does not close windows, so a field being typed in never loses the focus that saves it. Quit, an update and a restart for a permission therefore call `closing::save_windows` first. It sends `save-edits` to the main window, the image and video editors and the guide. Each page leaves its field, runs whatever it registered with `beforeClose`, and answers through `edits_saved`. A window that should be asked only needs `beforeClose`; `main.tsx` answers for a page that has nothing registered.
- The windows stay open, so that a failed update loses nothing. A window that gives no answer within 5 s is given up on.
- A page whose save failed refuses, as it refuses its first close. Quit then stays open and brings that window forward, and the update fails with a message. Trying again goes ahead, like a second close.
- `closing::finish_windows` also ends a step capture first and waits up to 10 s for its last clicks. Call neither on the main thread: the pages' answers arrive there.

## Starting a capture

The tray, hub, shortcuts, `--open` and the Library's New capture all reach `actions::dispatch`. Its checks are in this order for a reason:

1. The windows of a finished capture that still show the tick are released, or they would be in the next capture.
2. Step capture toggles, and Record or Capture & record… stops a running recording. Neither may need the overlay or a permission.
3. `overlay::clear_stale` drops an abandoned selection. Without it, every later start is refused until the app restarts.
4. The Capture & record… shortcut closes its own open toolbar (`start_from_hotkey`).
5. Scrolling capture is refused on Wayland, and recording while step capture runs.
6. `permissions::ensure_screen_capture`; see [settings.md](settings.md#macos-permissions).
7. `overlay::begin` claims the session before the capture thread starts, so that a second press during the freeze cannot open a second overlay.

With `regionToolbar` on, `Action::Region` opens the toolbar on Capture → Region but does not restore the last region, while every other way to the toolbar does. `chooser` and `restore_region` are therefore separate facts of a session.

### Tray and hub

- Linux trays report no clicks, so `CLICK_OPENS_HUB` is off there and the icon shows its menu.
- Clicking the icon while the hub is open takes the hub's focus first, which hides it. `REOPEN_GUARD` (300 ms) stops that same click from opening it again.
- The hub hides and `HIDE_SETTLE` (180 ms) passes before a capture, so that it is not in the picture. A timed delay covers this wait.
- On macOS the icon's rectangle arrives in pixels of an unknown display. `icon_display` tries each display's own scale to find the right one. Where several fit, as with a 2x display beside a 1x one, the display with the pointer wins, because the icon was just clicked. The hub is then placed in points.
- `hub_open` hides the hub only after the main window is up. Hiding Grab-it's only focused window first lets another app become active, and the main window opens behind it.
- A capture started in the Library hides the Library, polls until everything has been quiet for a second, and brings it back with any new editor kept in front. This does not happen on Wayland, nor when the action only stops a recording.
- `hub_size` makes the hub shorter where it would not fit the work area, and its list scrolls.
- The Monitor submenu is listed again when the pointer reaches the icon, and on Linux, which has no such event, when GDK reports a change of monitors. Each entry is matched to the display it named (`monitor_named`), not to its index alone. The work runs on its own thread, because changing the menu waits for the main one.
- Quit runs off the main thread. It first lets a running recording finish, and then [the windows save](#saving-before-grab-it-ends).

## Reading the screen

| Platform | Reader | Falls back to |
| --- | --- | --- |
| macOS 14 and later | `SCScreenshotManager`, for displays (all at once) and windows | xcap, for one display or for all |
| Windows | GDI into a layered window (`freeze.rs`) for the overlay, xcap for the rest | xcap over the live desktop |
| X11 | MIT-SHM (`x11_shm.rs`) for monitors, the window's frame (`x11_windows.rs`) for windows | `GetImage` (`read_without_shm`) for monitors, xcap for windows |
| Wayland | The Screenshot portal | |

- ScreenCaptureKit is linked weakly in `build.rs`, because it does not exist before macOS 12.3 and the app must still start there. Check `screenshot_available` before calling it.
- ScreenCaptureKit gives pictures in the display's own colours unless told otherwise, and the files and the page take them for sRGB, so on a P3 screen they looked paler and a picked `#FF0000` was `#EA3323`. `picture_config` therefore asks for sRGB, for screenshots and recordings alike. Colours outside sRGB are clipped. macOS 12 and 13 keep the display's colours: xcap takes the screenshots there and cannot convert them, and scrolling capture compares its pictures with those of a stream.
- `x11_shm` is not used on Wayland, even though XWayland sets `DISPLAY`. It is also skipped on a server without MIT-SHM and on a display that is not local. `ssh -X` cannot pass the file descriptor, and x11rb aborts on that, so `is_local_display` checks for the Unix socket first.
- The X11 pool remembers that a display has no MIT-SHM, but reconnects once after any other error. `GRAB_IT_DISABLE_X11_SHM` (any value except empty, `0` or `false`) turns the reader off.
- macOS lists windows and the foreground app in one pass (`screen::desktop`). xcap fetches the whole window list again for each property, which is too slow while the overlay opens. The list leaves out other window layers, transparent windows, and helpers that draw borders around windows.
- Grab-it's own Library, editor and guide windows can be picked like any other. Its overlays, pills, cards and pins cannot: `own_is_ordinary` tells them apart by title, so a new floating window needs a title that starts with "Grab-it ". Without this, pointing at the Library picked the window behind it.
- On Windows and X11, xcap gives a window's inside, without the title bar and borders that the system or window manager draws. `shown_windows` replaces it with `DWMWA_EXTENDED_FRAME_BOUNDS` on Windows, which leaves out the invisible resize border, and adds `_NET_FRAME_EXTENTS` on X11. `capture_window` covers the same area, because step capture places its marker by pairing the two.
- A GTK window that draws its own title bar keeps its shadow inside the X11 window, and `_GTK_FRAME_EXTENTS` says how wide it is. `x11_windows` takes it off, or desktop shows around the window, and a click in the shadow would count as one in the window.
- KWin paints title bars straight onto the screen and leaves the frame's own window unpainted, so an image read from it showed what was there before. With its compositor on, `take_frame_from_screen` reads the frame from the screen and the inside from the window. The part of a frame that is off the screen cannot be read and stays transparent, and a window that covers the frame shows in it.
- X11 windows on other workspaces are normally unmapped, so a window that is not viewable is left out. GNOME, Cinnamon and KDE can keep them mapped, so there the window's desktop is compared too. It is not compared under other window managers: tiling ones show a different desktop on each monitor.
- Xfce, MATE and KDE draw the wallpaper in a window of type `DESKTOP`, which spans every monitor on the first two. It is left out on X11, so that a click on the wallpaper takes the display, as it does elsewhere.
- X11 positions are always in pixels. xcap divides a monitor's by the display scale, and lists outputs, not monitors, so half of one split with `xrandr --setmonitor` was missing. `x11_monitors.rs` therefore lists RandR's monitors itself and knows each by its name's atom. GDK leaves out a monitor without an output, so the overlay for one is placed by RandR's own position.
- `MIN_VISIBLE` (16 points) ignores windows that show less than that. AeroSpace parks hidden windows with one corner on the screen.
- **macOS positions are points in xcap and pixels in Tauri.** `placement_monitor` matches a monitor by name, then by position: in points first on macOS, because the pixels of a 2x display can equal the points of the one beside it. Captured images are in pixels, so an image is larger than its monitor's size in points.
- In an `e2e` build, `GRAB_IT_E2E_CAPTURE` names a PNG that stands in for every monitor and window. Windows then skips the frozen screens, which would show the real desktop.

## Files on disk

```
<save folder>/
  originals/[YYYY-MM/]<name>.png               never modified
                      <name>.meta.json
                      <name>.annotations.json  see image-editor.md
                      <name>.assets/           see image-editor.md
  recordings/[YYYY-MM/]…                       see recording.md
  guides/Grab-it Guide <time>.guide.json
```

- `SaveDestination::reserve` names every screenshot, step, recording and command line capture. Nothing else may choose a name.
- A name is `YYYY-MM-DD HH-MM-SS`, in local time, then ` – <app>` when `includeAppName` is on, then ` (2)` and up. The app's name loses characters that some system refuses and is cut to 80 bytes. `byMonth` adds a `YYYY-MM` folder, which must be a real folder inside the media folder; a symlink elsewhere is refused.
- A name is taken when any of its sidecars exists, even without its media file, or the new capture would take over someone else's edits. An MP4 and a GIF also never share a name, because they would share a thumbnail. **A new kind of sidecar must be added to this list and to `library::extra_files`.**
- Reserving holds one process-wide lock and creates the file with `create_new`, so that two captures in one second get two names.
- Changing the layout or the save folder affects later saves only.

`<name>.meta.json` holds `captured_at` (RFC 3339, local time), `mode`, the size, the app, the window title, and:

- `scaleFactor`: image pixels per point, absent when unknown. The editor opens the capture at the size it had on screen from this.
- `pointer`: absent when there is none; see below.

Compatibility rules are in [saved-data.md](../standards/saved-data.md).

### Joining monitors

`stitched_scale` uses the densest monitor's scale on macOS. On Windows and Linux it uses the scale all monitors share; when they differ, the pixels are kept as they are and the scale is 1. Gaps between monitors stay transparent.

### The pointer

The pointer is never drawn into the original. `pointer::snapshot` reads it as the screen freezes, and `meta.json` keeps `x`, `y` (its hot spot in the saved image), `hotX`, `hotY`, `width`, `height` (of the pointer's own image) and `image` (a base64 PNG).

- On Windows the snapshot must come before the frozen screens are shown. Afterwards the pointer is over one of Grab-it's windows.
- `CursorImage` is premultiplied ARGB. Windows cannot give the alpha of every pointer, so it is drawn over black and over white and the alpha worked out from the difference (`from_backgrounds`). Parts that invert the screen, as in the text pointer, come out light over black and dark over white. A picture cannot hold that, so they become black with a white outline, which shows on any page.
- Its image is resized when the pointer's density and the capture's differ.
- There is none on Wayland, in scrolling captures, or when the hot spot is outside the captured area.
- With `showPointer` on, it is drawn into the clipboard's copy as well.

## The overlay

Each monitor has one borderless window showing its own frozen image, so that menus and tooltips can be captured. How opening is timed, and what was tried, is in [capture overlay performance](../analysis/capture-overlay-performance.md).

### Session

- `Phase` is `Idle`, `Opening` or `Open`. Every session has an id, and each asynchronous step checks it again, because the worker of a cancelled capture must not publish into the next one.
- `clear_stale` gives up an `Opening` older than 10 s, and an `Open` that is older than its time limit with no window on screen. It asks for visibility without holding the lock, because the answer comes from the main thread.
- A finished session is taken out of the state before its windows are destroyed, so that their `Destroyed` events find nothing to cancel. Closing an overlay by any other means, such as Alt+F4, cancels the selection.
- `prewarm_later` keeps a hidden overlay for each monitor, made shortly after start-up and after each selection. A page is used once, and labels are never reused, because an old page could answer for the new one.
- The page listens for `overlay-start` before its first `overlay_info` call, so that a start in between is not missed.
- `encode_for_page` runs on its own thread. It makes BMP on macOS, where WebKit decodes it natively, and PNG elsewhere: WebKitGTK is slower with BMP ([measured](../analysis/capture-overlay-performance.md#findings)), and WebView2 has not been checked.
- The last region is kept in memory only. It is found again by the monitor's name and size, then by its index and size, and is not offered when it would be clipped. On Windows the name is the model, so `same_monitor` tells identical monitors apart by position, then by index.

### Showing the windows

| Platform | How the overlay appears |
| --- | --- |
| macOS | See-through and shown at once. The image slots in under the tint. Two frames after it is painted, the page calls `overlay_opaque`, which lets the window server stop blending. Any earlier flashes black. `dismiss` hides the window and makes it see-through again before destroying it. |
| Windows | `freeze.rs` shows the frozen screens as soon as they are read. The overlays appear together once every page has called `overlay_ready`, each directly above its frozen screen, and `overlay-revealed` then starts the tint. |
| X11 | Each overlay stays hidden until its own image is painted. |

- `READY_TIMEOUT` is 4 s on Windows and 1.5 s elsewhere. A page that has not answered by then ends the session with an error on macOS and Windows. On X11 the windows are shown instead, so that the user can see and cancel them.
- **Windows**: frozen screens never activate, or the open menu being captured would close. On dismissal they close before the overlays, or the desktop flashes without its tint. `without_transitions` turns off the system's fade. `fit_windows_overlay` measures the window and applies the place again, up to twice, because moving it to a monitor with another scale makes Windows resize it.
- **macOS**: windows are placed in points (`logical_frame`), because tao converts pixels with the scale of the display the window is on now. The size goes before the position there, since macOS resizes from the bottom-left corner; on Windows the position goes first. The window level is raised before placing, or the window cannot cover the menu bar.
- **X11**: `cover_monitor` asks for fullscreen, or KWin and Mutter keep the window out of a panel's space and the frozen picture is squeezed, and KWin takes presses in the screen's corner. It also fixes the size before the window is first shown. tao does so only after the first configure event: until then a press within 5 px of an edge starts a resize, and GTK's default of 800×600 stays as a minimum, which is too tall for a 1080p monitor at 200%.
- `render_at_display_rate` turns off WebKit's preference for 60 frames a second through private selectors, each checked first.
- `top_inset` keeps the toolbar clear of the menu bar and the notch.

### Focus

- The overlay under the pointer is shown last, so that it has the keyboard. Windows use `accept_first_mouse`, or macOS spends the first click on activation.
- WebKit sends mouse moves only to the key window. With more than one display on macOS, `follow_pointer` makes the overlay under the pointer key every 16 ms, except while a button is held.
- `panel.rs` lets the overlay and hub take keys without activating Grab-it, so that the captured app keeps its look and focus. It marks the window and replaces `_isNonactivatingPanel` and `canBecomeMainWindow` for marked windows. Changing the window's class instead breaks WebKit's observers. The window must be borderless, or AeroSpace manages it, and must be built unfocused, because wry activates the app otherwise. If the private methods are missing, the app activates in the usual way.
- **On X11 a window manager refuses the focus to a window whose user time is old**, and a global shortcut never reaches GTK, so GTK's own is. The keys then went to the app underneath. `x11_focus::ask` sets the window's user time from the server's clock before it is shown, and asks for the focus with a fresh time once it is on screen. Only another display's overlay counts as already having it: a capture started from the Library must still take the keys from the Library's window. If no overlay is active 100 ms later, it grabs the keyboard through GDK. The grab ends with the window, and the window manager gives the focus back to the last app.
- `give_back_focus` returns to the previous app before the windows go, except when the editor opens next.

### The page

- Pointer moves are rendered with `flushSync` before the event returns. The loupe and colour text are written straight to the DOM, and moving pieces are placed with transforms.
- **Nothing that follows the pointer may have a CSS transition.** `App.css` answers reduced motion with `transition: none` for the same reason: even a tiny duration makes every property animate.
- The page listens for moves and the release on `window`. WebKitGTK sends those of a drag that has left the window to `<html>`, so the overlay's own element never gets them.
- Windows draws the tint as one element with a hole (`cutoutPath`), because a scaled WebView2 clips the stretched pieces other platforms use.
- `css_to_image_rect` turns a selection into image pixels with the image's width over the page's width, which holds whatever the monitor's scale is, and rounds outwards. `fromImagePixels` insets a typed size by a thousandth of a pixel, so that the rounding does not add one.
- The loupe and the guide lines are put away while the pointer is on a held area or its handles, because they covered what was being adjusted. A handle being dragged brings the loupe back. The size chip also leaves during a drag, for a plain label above the area.
- Arrow keys move a held area through `nudgeBox`, which counts in image pixels, so one press is one pixel in the capture at any display scale.
- Without a held area, an arrow key places one in the middle (`byKeys`), and a plain region or text capture then holds its area until `Enter`, as the toolbar does. In Window the arrow keys go through the windows that `showingPoint` finds a visible part of, and put the pointer's place there, so the rest works as if the mouse pointed at it. A covered window is skipped, because it is cropped from the frozen image. The keys reach only the display that has the keyboard.
- The sizes in `Loupe.tsx` and `loupe.css` must match.
- `pointerRest.ts` remembers where the pointer last rested before it reached the toolbar, so that the window it pointed at stays chosen on the way.
- In a region capture, a click without a drag takes the window under it, or the display (`regionShortcut`). In Capture & record… a click on the bare desktop does nothing.
- With an area held, a click outside it lets the area go. In Record and Scroll it holds the window under the click instead, which is outlined first. Capture does not, because a click on a window there captures it at once, and the click may only have meant to drop the area.
- Each display has its own page. `overlay-choice` keeps their toolbars in step. Tauri delivers events to every page whatever the target, so for `overlay-hold` each page asks `overlay_held_elsewhere` whether it is meant. `Enter` on a display with nothing to confirm sends `overlay-confirm`, and the display that held an area last, or has the pointer, confirms its own.
- The toolbar's breakpoints in `toolbarLayout` are the widths its row needs with a region held. Measure again after adding a control.

### Taking the capture

- A region is cropped from the frozen image. So is a window, unless part of it is off the monitor, when it is captured again live.
- `Choice` (tool, mode, delay, scroll by hand) from the page is honoured only in a session with the toolbar. The timer applies only to `Intent::Capture` and is at most 10 s. A timed capture reads the live screen when the time is up, and a window is cropped from it, because menus are windows of their own. It keeps its own area, so that a capture made during the countdown cannot change it. `timed_capture_blocked` says so when an overlay is open at that moment.
- A capture's tick waits for `capture-kept`, which `finish` sends only once the file is saved and which says whether it was copied too. A capture that fails shows no tick, and the card gives the reason.
- With `toolbarTick` on, the windows stay for `TICK_HOLD` (1.3 s) to show the tick. The next start hides them and waits 50 ms on the capture thread before reading the screen.
- `finish` copies the capture when `copyToClipboard` is on, then shows Quick Access, opens the editor or does nothing. A failed copy never loses the saved file, and a capture that cannot be saved goes to the clipboard even with `copyToClipboard` off, since nothing else would hold it. The PNG is encoded once, and macOS puts the same bytes on the clipboard unless the pointer is drawn in.
- Capture text looks for codes first, then text. AI may then replace the copied text only if the clipboard still holds it. See [library.md](library.md#text-recognition) and [ai.md](ai.md).

`GRAB_IT_TRACE_OVERLAY=1` prints how long opening takes. `GRAB_IT_OVERLAY_BENCH` is described in the performance analysis.

## Scrolling capture

The overlay opens with Scroll chosen, then `scroll.rs` reads the area repeatedly and `stitch.rs` joins the frames. The frame sources are in [recording.md](recording.md#grabbing-frames).

- `scroll::start_lock` allows one recording or scrolling capture at a time. `StartError::Busy` is only logged, so that a refused start does not touch the running one's bar. A scrolling capture refused by a running recording has closed its overlay by then, so it gives `StartError::Failed` and a message instead.
- **No other capture starts while one scrolls.** Its overlay would cover the page, and the views would then look the same, as at the page's end. `dispatch`, `steps::start` and `timed_capture_blocked` ask `scroll::holds_back_another`, which has the bar say why for 5 s: a Quick Access card could lie over the area and be read into the picture. Once the capture is being saved nothing is read, so the card says it then.
- Scrolling for the user needs Accessibility on macOS. `AXIsProcessTrusted` never prompts, so without it the user scrolls. The page checks again every second. This fallback is not saved; only the user's own choice goes into `scrollByHand`.
- The pointer moves to the middle of the area before the frame source opens. Buffered frames would otherwise report the old position, which looks like the user taking over.
- Once the user moves the pointer more than 8 points, they scroll from then on. Automatic scrolling does not resume.
- macOS gets scroll events in pixels that Grab-it posts itself, because rdev's are one point each. Windows moves the pointer with `SetCursorPos`, because rdev loses negative desktop positions. The horizontal direction is reversed on macOS.
- Buffered and synchronous readers do not give identical pixels, so one capture uses only one of them. `restart_stitch` chooses the buffered one only if it can leave the pointer out and delivers its own frames in time.
- `AutoScroll::after` decides what follows each view. It never scrolls on from a lost one: the next view would be further from the reference. A wheel notch is not the same distance everywhere, so the first step is a single small one. From then on a step is at most a third of the part that moves (`Stitcher::moving_length`, the area without its fixed header and footer), at the pixels per notch measured so far. A third of the whole area was too much under a tall header: too few rows overlapped to be sure.
- After a lost view of its own making, `AutoScroll` wheels back once or twice (`RETREATS`) before it hands over, and then asks the user to scroll back a little. Scrolling on cannot help, since the join is behind.
- A failed read is tried again, and after `READ_ATTEMPTS` what was joined is saved.
- The bar is placed outside the area where there is room, and is kept out of the picture on Windows and macOS. On X11, when it covers the area, `grab_clean` hides it for every read and waits until it is off the screen.
- The bar never takes focus, so `Esc` and a bare `Enter` (the numpad's too) are held as global shortcuts while a capture runs. Every path that unregisters all shortcuts must call `restore_scroll_keys`. They must be let go at once when the bar closes; see [hotkeys](settings.md#hotkeys) for why X11 has its own code. Closing the bar cancels.
- Holding `Enter` costs someone who scrolls by hand a line break in the page, but one typed there would move the content and stop the views joining. The bar shows **↵** only while the hold worked (`enterFinishes`), so another app that already owns the key is never promised it.
- `Enter` does nothing for the first 700 ms, because the press that chose **Start scrolling** may still be repeating. On Windows and macOS the hold outlives the bar until the key is up, or its repeats would reach the app underneath; an X11 grab already lasts until then.
- The guide appears on one display. `guidePlace.ts` moves it only when it would cover the area, its handles or its size, to the first of bottom, top, left and right that is clear. An area that leaves no room gets it inside, above the bottom handles, folded to its first line until the pointer or the focus is on it. Its place is always worked out from the unfolded size, or folding would move it and unfold it again. It stays put while the area is being drawn.
- `SCROLL_DOCS_URL` is written in both `overlay.rs` and `ScrollGuide.tsx`.

### Joining frames

`Stitcher` compares hashes of each row in 48 vertical strips and finds the offset most strips agree on.

- **It refuses rather than guesses.** Too little support, or a second offset nearly as good, gives `Lost`. A lost frame never replaces the reference, so scrolling back joins again.
- The expected offset decides only between near equals. Without other evidence it counts only when nearly every row matches there, as on a blank stretch.
- Rows repeated many times, such as lines of a table, are ignored as evidence for an offset. A strip with nothing else is checked against the offset the others found, and is never taken for fixed without rows that stayed.
- Similar cards or rows also match one pitch too early or late. The offset with clearly fewer rows that match nothing wins (`Exactness`), and while Grab-it scrolls, one against the wheel is only a last resort.
- Until the direction is known, down wins over sideways unless sideways matches clearly better. While Grab-it scrolls, sideways counts only when down matches nothing.
- One band of rows that lines up with nothing, such as a playing video, is left out when the rest matches almost exactly. The same rule tells a stopped page with a video from a lost view.
- Two blank views look the same whether the page moved or ended. `across_blank` returns `Push::Blank` and keeps the steps aside; they are added only once more of the page appears, so a blank end adds nothing. By hand there is no known step, so the smallest offset that fits is used. A blank page is given 40 steps (`MAX_BLANK_STEPS`) before it counts as the end.
- Strips that do not move are fixed: a side bar appears once, in the first frame, and is then filled with its commonest colour. That colour must be in the first frame and in the one where the strip is first seen to stay (`strip_colour`), or a tall page header that has scrolled away since could give its own. Headers and footers that stay put appear once. A row that has only just come into view is not evidence that its strip is fixed.
- A fixed side bar can end before the page does, above a full-width footer. `Sides::spans` holds the rows of the area in which each side bar was seen to stay, less what the page has pushed it along (`Match::slid`). When two neighbouring strips show something new outside those rows, it is the page's: from there on the strips are kept, and only what still stays in place is filled. The next view settles it (`settle_sides`): rows that did not move with the page were the side bar changing, and are filled after all.
- A scrollbar is too plain for the strips to tell it from the page. `scrollbar` looks at the last 40 columns instead: those that change less where they are than where the page went are the bar. Each must also have changed in place, as a thumb makes it do, or a fixed sidebar on the right, or beside the bar, would be taken for part of it. The thumb moves along its track, so where it has left shows the track's colour afterwards, and where it has arrived showed it before. The top and bottom 24 px and the rows under fixed headers are not measured, because arrows sit there and change too. A thumb at the start of its track therefore shows only the end that arrives, and every change inside has the same sense, lighter or darker. `thumb_starts_outside` then looks for the other end in the rows left out, and failing that takes the longer stretch for the track. Its thumb and arrows are kept in the first view, and its track is drawn over the rest.
- The edge and rounded corners of a captured window are rewritten from the inside of later frames, or they would repeat down the picture.
- The result stops at 30,000 pixels (`MAX_LENGTH`).

## Step capture

Each click while it runs saves a capture and adds a step to a guide. It shares the rdev listener with recording, so the two cannot run together, and it needs Input Monitoring on macOS.

- The window under the click is captured. A window under 400×300 points, a menu or the desktop gives the whole monitor instead.
- Frames are grabbed on one thread and saved on another, so that saving does not delay the next click's picture. The save folder is fixed when the session starts.
- **Never hold `SESSION` while waiting for the main thread.** The main thread asks for it in `stop`, `is_running` and `tally`. Opening a session hides the Quick Access card, which waits for the main thread, so `STARTING` marks that time instead, and a second start is ignored meanwhile.
- The second click of a double-click adds no step. Nor does a click that repeats the last one: same window, within 24 pixels, and nearly the same picture.
- **The click that stops the session must not become a step.** Windows and macOS drop a click made up to 2 s before the stop, because the tray and hub are Grab-it's own there. Windows also drops the last clicks on the taskbar and its overflow area, which open the tray. Linux drops the last two clicks, because the tray's menu belongs to another process. These last two rules look back at most 15 s. Stopping from the keyboard or the pill drops none.
- `steps_bar::taken` tells the pill how many steps are taken, as each click is read. Counting saved steps would lag, because the newest clicks are held back until they cannot be the click that stops the session. Steps that cannot be read or saved are counted beside them. Neither number ever goes down, so the pill keeps the highest of each, since the two threads that count may be heard out of order. The page asks once as well, for a step taken before it listened.
- A step is refused when the guide cannot be read. Starting an empty guide in its place would drop the steps before it. For the same reason stopping deletes a guide only when it was read and has no steps.
- Steps wait `HOVER_LEAD` (100 ms) before they are saved, because the tray can report that the pointer is over its icon after the click itself.
- AI descriptions are written on their own thread, and replace a step's text only while it is still the fallback, "Click in <app>".

A guide is `{"version": 1, "steps": [{"capture", "description"}]}`.

- `capture` is the path from the save folder of that time, with `/` on every system. `resolve_capture` refuses anything that leaves the folder.
- `step_file` looks first in the folder that holds the guide's own `guides/`, then in the current save folder, so a guide outlives a change of save folder and a move of its captures.
- **A guide follows a renamed capture.** `library_rename` calls `follow_rename`, which rewrites the step in every guide above the capture. A guide it cannot read is left alone. `RENAMED` keeps the renames made since the app started, by the folder's real path, because the Library stores real paths while a guide uses the save folder as it was chosen (a link, or a short `RUNNER~1` name on Windows), so an open Guide window that still sends the old name neither loses the picture nor writes the old name back. Another capture can have the old name by then, so `name_in_guide` looks first for the renamed one among the steps the guide lists.
- The numbered marker is a `step` shape with its own `number` in the capture's annotations. Reordering rewrites the numbers there, except in edits it cannot read. Deleting a step keeps its capture.
- The Guide window draws each step with `renderCapture`, for the page and the export alike, so both match the editor's Copy. It sets the badge's number itself, because the sidecar may not be rewritten yet. Export and Copy wait for the drawing to finish.
- **Export and Copy read the steps' edits again first.** A step can be blurred in the editor while the guide is open, and its old picture would show what the blur hides. When the edits cannot be read, nothing is exported. The page also draws changed steps again on `LIBRARY_CHANGED_EVENT`, which the editor sends after each save. A step whose capture was renamed is found by its place (`mergeEdits`).
- **A step whose edits cannot be read has no picture.** Showing the bare capture would reveal what its blurs hide. That step, one with a missing capture and one with a damaged capture are exported with their number and description, and the window names them.
- `GUIDE_WRITE` covers every change to the file, because descriptions arrive while the user edits. A guide without steps is deleted.
- Only a new guide makes its folder (`create_guide`). `write_guide` fails when the folder is missing, because the drive or share that holds the guide may come back, and a new folder in its place would take the edits away from it.
- The Guide window holds its close with `beforeClose`, as the [image editor](image-editor.md) does, until the description being typed is saved. `capabilities/guide.json` lets it destroy itself afterwards.
- Another guide takes the same window by loading its page again, which skips `beforeClose`. `steps::show_guide` therefore asks the page to [save](#saving-before-grab-it-ends) first, while `OPEN_GUIDE` still names the old guide, because `guide_save` writes to whatever that names. If the old guide cannot be saved, it keeps the window and a message says so.
- `guide_export` runs off the main thread, since a long guide takes a second or more, and it stores the PNGs in Word and PowerPoint files as they are, because they are compressed already.
- PowerPoint shrinks text to its box only once the text is edited. `heading_fit` therefore estimates the lines of a description, picks the size that fits, and for a very long one makes the box higher and moves the picture down.
- **A Markdown export touches only its own pictures.** The file it replaces shows which `<name> images` folder is its own, and which pictures in it belonged to steps that are gone. A folder with files that the replaced file does not link to belongs to something else, such as a guide that was renamed, so the export takes `<name> images (2)`.
- `guide_export.rs` writes the Word and PowerPoint files by hand, without a library. `escape` turns the soft line break that PowerPoint copies (`U+000B`) into a line break, and leaves out every other character XML 1.0 forbids, because one makes the whole file invalid. The page renders the images and sends them in.

## Pills and timed capture

- `steps_bar::open_pill` makes the small always-on-top windows. They never take focus, so that open menus stay open, and are kept out of captures where the system allows it. On Linux they are resizable, because GTK holds a fixed window at its first size.
- The timed pill does not hold `Enter` as the scrolling bar does, because the menu being set up needs it. It shows **↵** only while its window has the keyboard.
- A timed capture closes its pill 150 ms before reading the screen on every platform, because X11 cannot leave a window out.
- `timer_bar` counts generations: a new countdown, Cancel and the end each raise the number, and only the current one may capture. Its label must be free before a new pill opens, so `destroy_and_wait` runs under the `WINDOW` lock.

## Quick Access

- A capture, recording or export that is saved but cannot be added to the Library, as when the disk is full, says so on its card (`note`, or `fallback` for a recording). A capture's card is then shown whatever **After a capture** is set to, because nothing else would tell. The next rescan adds it.
- **Show last capture** shows the capture remembered for this run. When there is none, or its file was renamed or deleted, it shows the Library's newest one. The card never says *Copied* then, because nothing was.
- There is one window, hidden and used again, that never takes focus. It opens on the display `steps_bar::pointer_display` finds, and is placed in points on macOS.
- On Windows, tao forgets that a window was built unfocused, so its `show()` activates it. Windows that must never take focus go through `windows::show_without_focus`, which calls `ShowWindow` directly. tao then doesn't know the window is visible: hide it with `windows::hide_unfocused`, and call anything that changes its style, such as `set_ignore_cursor_events`, before it is shown.
- On X11, tao lets such a window take the focus once it has been drawn, so that it can be clicked. Xfwm and KWin then gave it the keyboard the next time it was shown, or while it was still appearing. `show_without_focus` turns off GTK's focus on map, which sets the window's user time to 0 and asks the window manager to leave the focus alone. Wayland has no such request: the desktop decides.
- `hide_for_capture` takes the card off the screen before a capture, step capture or agent recording starts, and waits until the desktop has redrawn. The item stays in `current`, so **Show last capture** brings it back.
- **The card checks that the pointer is really on it.** It swaps its content and moves under the pointer, and a `mouseleave` can be lost, which held the timer for good. While it thinks it is hovered, the page asks `quick_hovered` once a second, which on X11 reads the pointer from the server. The page's own `:hover` is no help: WebKit keeps it until the next mouse event.
- For half a second after Delete or Undo the new card ignores clicks. **Pin** appears where **Undo** was, and a double click pinned the capture.
- **Delete waits for the card.** The file stays where it is while the card says *Deleted* and offers **Undo**. It moves to the Trash when that card closes, is replaced, or Grab-it quits (`settle_deletion`). Undo therefore works on every platform, though not every Trash can give a file back, and a crash keeps the file.
- On Linux a larger desktop text size makes the card's text larger but not its window. The buttons with a word share the row by the length of the word and give way first. **Show in folder** and **Delete** keep their size, so that neither leaves the card.
- The window is as tall as its item (`QuickItem::height`), and its place is worked out again when the item changes. On Linux its height is set with a size request, not by making it resizable: Tauri gives a resizable window without a frame an invisible edge for resizing, which works from an old position after the window moves and takes clicks meant for the buttons. It is placed again once shown, because a window manager may first move it to fit its last height.
- **Copy** draws the pointer in when `showPointer` is on, as the first copy did.
- **Copy and Pin never give out the original of an edited capture.** The page asks `quick_edits` at each click, draws saved edits with `renderCapture` and sends the result to `editor_copy` or `editor_pin`. These commands go by the card's generation rather than a Library id, because `grab-it --open quick` can show a file the Library does not have. `quick_action` checks the sidecar again and refuses, so an edit saved in between, or edits this build cannot read, give an error and not the original. Dragging hands over the file, and its tooltip says it is the original.
- A rename in the Library reaches the card, the remembered capture and a deletion that still offers **Undo** (`follow_rename`). **Delete** and a recording's **Copy** refuse a file that is gone, such as one renamed in the file manager, since both would otherwise report success.
- While the edits are drawn the card stays and takes no other action, because a hidden window is not given the frame that drawing waits for. A newer card drops the result, so it never replaces a newer copy.
- Every item has a `generation`. Actions, dismissals and replacements for an older one are dropped, so that a late click or a finished AI request cannot act on a newer card. `replace` keeps the lock while it tells the page, so updates arrive in order. The page reads `quick_info` again after it subscribes.
- Wayland has no way for a window to choose its place or stay on top, and GTK drops both requests without an error. `windows::desktop_places_windows` finds this from the display GTK opened, not from `WAYLAND_DISPLAY`, because with `GDK_BACKEND=x11` Grab-it runs through XWayland, where both work. Settings and the first pin then say so. Layer-shell would allow it, but GNOME does not support it.
- The time on screen comes from Appearance; 0 means until closed. Errors stay at least 10 s and recordings at least 12 s. Unfinished work does not time out.
- Links in codes open only when the user clicks them.
- `quick_drag` answers when the native drag ends. GTK asks for the data after the drop, so the provider stays connected until `drag-end`.
- `CORNER_RADIUS` in `quick.rs` and `hub.rs` (macOS) must match the radius in their CSS.

## Pins

- A pin's window is never smaller than `MIN_WINDOW`, the room its toolbar and a message need, so the image can be smaller than its window. `Pin.shown` holds the size the image was last given; zooming starts from there, unless the user has resized the window by hand.
- Without a compositor on X11 a faded pin turns black instead of see-through, so `PinInfo.can_fade` takes the slider away and stops the wheel from fading. It is read when the pin opens.
- The edge is a dark line around a light one, drawn over the image, so that it shows on any background. An inset shadow on the pin itself is covered by the image.
- A wheel zoom keeps the point under the pointer in place, the keys keep the middle, and the buttons keep the corner their toolbar hangs from, so that it stays under the pointer. Wheel events come faster than the window manager answers, so for 400 ms after a zoom `pin_zoom` works from the place it last asked for (`Zooming`), not from the window's. Wayland ignores the place, and the pin grows from its corner.
- The largest size is set because Windows otherwise stops a resizable window at the size of the desktop, which held back tall pins.
- A locked pin lets clicks through, so it cannot unlock itself. The tray's Unlock pinned captures is the only way back.
- A pin outlives its file. It keeps the PNG it shows, so Copy works after the capture is renamed or deleted, and it remembers the capture's Library id, so Annotate opens the file under its present name.
- A pin made in the editor is a copy in `pins/` in the app's cache folder. It is deleted when the pin closes, and `clear_stale` empties the folder at start-up.

## Clipboard

All writes go through `file_clipboard.rs`, so that each plays the sound once.

- `copy_image` and `copy_files` wait for the main thread on macOS and Linux, so call them from another thread.
- macOS gets PNG and TIFF, because some apps read only one. Files go as file URLs on macOS, `CF_HDROP` on Windows, and `text/uri-list` with GNOME's own format on Linux.
- On X11 a picture goes through GTK's clipboard, like files. `arboard`, which the clipboard plugin uses, sends it as one X11 request, and the server takes at most 16 MB in one: the program pasting then waited for an answer that never came. GTK sends it in pieces.
- What GTK holds, pictures and files, is marked as storable, and on X11 `hand_over` gives it to the clipboard manager when Grab-it quits, as `arboard` does with what it holds. A manager that was not given the files' formats kept only their paths as text. Without a manager they go with the app.
- On Wayland pictures stay with `arboard`. It can write to the clipboard without a focused window where the desktop has the data-control protocol, and GTK cannot.
- Windows opens the clipboard up to 10 times, because another app may be holding it.

### Copy sound

- `copySound` and `copySoundVolume` are mirrored in `clipboard_sound::Preference`, so that a copy never waits for the settings lock.
- Text that AI tidies after a first copy is silent (`CopySound::tidied`), because the user has already heard one.
- Grab-it's sound must not be recorded. `record::playback_ticket` gives no ticket during a recording, and one that starts stops the sound.
- A failure never affects the copy. Only the preview in Settings reports that there is no output. A volume of 0 opens no output.
- Linux writes the whole clip to ALSA at once. The CPAL callback used on Windows and macOS ran dry there while the overlay was closing.
- The WAV is embedded and read as a 44-byte header followed by 48 kHz mono 16-bit samples, and a test pins its checksum. Do not edit it to change the loudness. Its source and licence are in `src-tauri/sounds/LICENSE.md`.

## Wayland

Apps cannot read the screen or watch the mouse there, so the desktop's portals do the work.

- The Screenshot portal takes the picture. It opens the desktop's own picker for region, window and monitor captures, but not for the whole screen. Capture & record… opens the picker too, without the toolbar. The portal's temporary file is deleted once it has been read.
- GNOME must allow whole-screen captures once, and shows its question only to the app in front. A hotkey or the tray has no window, so the request is refused (`Other`). `ask_to_capture` then opens a small window, asks again, closes it and takes the picture anew, because the first one shows that window. It asks once per run. After that, or after **Deny**, the error says where GNOME keeps the permission. Other desktops ask without a window, so there a refusal only gets a message.
- KDE's picker offers only the full screen, the current screen and the active window. There Region, Window, Text and Capture & record… take the whole screen without a picker (`crops_itself`) and open the overlay on it. `split_monitors` cuts the picture at the monitors' edges; KWin draws it at the densest monitor's scale, so one factor fits all. GTK cannot place a window on Wayland, but it can ask for fullscreen on a monitor, which `cover_monitor_at` does.
- Apps cannot list windows on Wayland, and xcap would list only those of XWayland. `overlay::lists_windows` is false there, so the overlay offers no window to click and **Tab** does not open the toolbar.
- **A closed picker is not a failure.** The portal answers 1 for cancelled and 2 for anything else, but GNOME and wlroots desktops also answer 2 when the user backs out. `was_closed` takes 2 as cancelled on them, unless it came within 250 ms, when nobody can have seen a picker. KDE answers 1, so 2 is a failure there.
- The picker does not report a region, an app, a scale or the pointer. Repeat last region is unavailable, and `meta.json` lacks those fields.
- Recording, scrolling capture and step capture are refused with a message.
- Shortcuts go through the GlobalShortcuts portal; see [settings.md](settings.md#hotkeys).
