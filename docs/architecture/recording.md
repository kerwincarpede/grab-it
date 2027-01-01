# Recording

How Grab-it records one rectangle of one monitor to an MP4 or a GIF: the session and its windows, frame grabbing, encoding, sound, overlays, the webcam bubble, ffmpeg at run time, and how recordings join the Library. Editing and exporting a recording is in [video-editor.md](video-editor.md).

## Files

Rust paths are under `src/grab-it/src-tauri/`, TypeScript paths under `src/grab-it/`.

| Path | Owns |
| --- | --- |
| `src/record.rs` | The session, its controls and commands, `record_mp4`, `record_gif`, `Pacer`, the pointer sidecar |
| `src/frames.rs` | The `FrameSource` trait and each platform's frame grabber |
| `src/screencapturekit.rs` | macOS `VideoStream` for recording (also screenshots, see [capture.md](capture.md)) |
| `src/x11_shm.rs` | X11 MIT-SHM reads for recording (also screen freezes) |
| `src/x11_damage.rs` | Asking XDamage whether the recorded area was drawn on |
| `src/pixel_format.rs`, `src/pixel_rows.rs` | `NativeFrame`, and `FrameConverter` from BGRA/RGBA to the encoder's YUV; its inner loops, row by row |
| `src/fragments.rs` | Counting the frames in a fragmented MP4, cutting off an unfinished end, and writing its length |
| `src/gif_writer.rs` | Writing a GIF: palettes, what changed, and delays |
| `src/pointer.rs` | Reading and drawing the pointer, shared with captures |
| `src/ffmpeg.rs` | Finding, downloading and probing ffmpeg, encoding (`Video`), muxing sound |
| `src/audio.rs`, `src/audio/system_mac.rs` | Microphone and system sound to WAV, silence, cutting, the setup level meter |
| `src/noise.rs` | The bundled noise removal model |
| `src/unfinished.rs` | Adding the sound to a recording that Grab-it could not finish, and removing abandoned sound |
| `src/input.rs`, `src/frame_overlays.rs` | Global clicks and keys, and drawing them into frames |
| `src/webcam.rs`, `src/segmentation.rs`, `src/webcam/` (page) | The webcam bubble and its background removal |
| `src/record_bar.rs`, `src/recordbar/` (page) | The recording toolbar and where it sits |
| `src/compositor.rs` | Whether see-through windows work here |
| `src/record_frame.rs`, `src/recordframe/` (page) | The outline around the recorded area, and the countdown number |
| `src/overlay/RecordSetup.tsx`, `recordOptions.ts`, `recordSources.tsx` | The setup toolbar and recording options in the capture overlay |
| `benches/record.rs` | Times frame conversion and the ffmpeg pipe (`cargo bench --features bench --bench record`) |

## Session lifecycle

`record::start` (or `start_with`, with `AgentOptions` for `grab-it record`) runs off the main thread, because opening windows and asking for permissions waits on it.

- Recording is refused on Wayland, where only the desktop may read the screen. The checks are in the callers (`actions::dispatch` and `agent.rs`), not in `record::start`.
- Only one recording or scrolling capture runs at a time; `scroll::start_lock` and `ensure_idle` guard both. A recording is also refused while a step capture runs, because both use the one listener in `input.rs` and a recording that ends would disconnect it.
- The format is decided at the start. If the settings ask for MP4 and ffmpeg is not ready, the recording is a GIF, the card says why, and ffmpeg is prepared for next time.
- The output file is reserved as an empty file straight away (`reserve_recording`). A Library rescan ignores empty recordings for this reason.
- The order before the first frame matters. Permissions are asked first, then the toolbar, outline and webcam open, then the countdown runs, then at least `SETTLE_DELAY` (200 ms) has passed so that the desktop has repainted without the overlay. The countdown's end is published again once the windows are open, because opening them takes time and the number would otherwise run out before the recording starts. On Linux, where the number is on the recorded screen, the delay counts from when the number was taken away, so it also applies after Start now. The webcam opens before the countdown so that the camera is running by the first frame. The click and key listener connects after the delay, so the click that chose the area is not drawn. What it hears during a pause, including the click on Resume, is dropped (`Overlays::skip_input`).
- The settings are read again when the countdown ends, so a sound that was turned off meanwhile is never opened, and another microphone chosen meanwhile is used. One turned on meanwhile waits for the next recording, because its permission is asked at the start. During the recording, `settings_changed` mutes a sound or closes the webcam when its setting is turned off. It acts only on a setting that changed, as `set_recording` writes the whole section and would otherwise undo what was chosen on the toolbar.
- Stop during the countdown discards: there is nothing to keep. Restart and Discard stop the recording and move it with its sidecars to the Trash (`discard_recording`). Nothing is ever deleted for good there: where the Trash refuses it or there is none, the recording stays in the Library and a notice says so. After a Restart the card of the next recording says it instead, so that the notice is not in that recording. The menu asks once when ten seconds or more would go. Restart then starts again on the same area with the same `Choices` (what is muted, and whether the webcam shows), leaving the toolbar and outline open. Everything else is read from the settings again.
- A recording also stops from the tray, from its own Stop shortcut, and from the Record or Capture & record… shortcut (`Action::stops_recording`). The Pause and Stop shortcuts are registered only while a session exists; see [settings.md](settings.md#hotkeys). Every way of closing Grab-it finishes the recording first; see [Closing](#closing-while-something-is-unfinished).
- A failed screen read does not end a recording, because a UAC prompt, the lock screen and a display change all stop reads for a while. The last frame is repeated, and `frames::Lasting` opens the screen again every 2 seconds, falling back like a first open. It opens only a monitor with the same name, size and place, so that another screen is never recorded by mistake. It gives up after 60 seconds, or 10 once that monitor is gone. A recording that ends this way, or because the area changed size, is kept, and its card says it ended early (`Controls::end_early`).
- A recording of a whole display pauses on its last picture, and ends after those 10 seconds, when the display gets another resolution (`WholeDisplay`). Its rectangle would otherwise cover only the top-left part of a larger one. A region or a window goes on at the same pixels for as long as they exist.
- **Stop Sharing** in the macOS menu bar ends a recording like Stop. ScreenCaptureKit then stops the stream with `SCStreamErrorUserStopped`, the one error after which the screen is not opened again (`stopped_by_user`).
- A recording that ffmpeg or the disk ends is kept too (see [When writing fails](#when-writing-fails)). Only one without a single whole piece is removed and reported as failed.
- If the file is not where it was written when the recording ends, because the save folder was moved or its drive is gone, nothing is deleted. The message says that what was recorded is still in that folder, and the Library lists it once the folder is back.
- Every start raises `RecordState::generation`. The clipboard sound takes a `playback_ticket` and stops when the generation changes, and gets no ticket while a session exists, so that Grab-it's own sounds are not recorded, even while paused. Any new sound the app plays needs the same check.

An agent's recording has no sound, webcam, countdown, clicks or keystrokes. It keeps the user's other settings, and announces itself with a notice rather than the Quick Access card.

### Closing while something is unfinished

- `tray::quit` calls `finish_before_quitting`: new recordings and exports are refused (`RecordState::closing`), the recording is stopped, and Grab-it waits for it and for running exports. Only the first quit waits (`begin_quitting`). A session leaves `RecordState::session` before its file is in the Library, so the wait is on the session's outcome (`latest`), not on the session going away.
- The wait has no time limit while the recording's files keep changing. It gives up after five minutes without a change.
- An export can take long, so `tray::quit` brings its editor forward and asks: **Quit Now** cancels every export and waits up to ten seconds for them to remove their files, **Quit When Saved** goes on waiting. Quitting again asks again.
- On macOS, Tauri's own Quit item sends `terminate:`, which Tauri reports only once it is too late to wait. `tray::app_menu` therefore replaces it in the default menu with an item that goes through `tray::quit`, like the tray's.
- The Dock, a log-out and a restart still send `terminate:`. tao's app delegate has no `applicationShouldTerminate:`, so `tray::finish_on_terminate` adds one. Apple does not say when AppKit looks for that method, so the delegate is set again afterwards, in a later turn of the main loop: at start, AppKit is still in the middle of telling the delegate that the app has launched.
- While something is unfinished, or a window is open that [may have to save](capture.md#saving-before-grab-it-ends), that method answers `NSTerminateLater`. AppKit then runs the main loop in the modal panel mode, one of the common modes tao listens in, until it gets a reply. `mac::leave` must reply rather than call `app.exit`, which would stop the wrong loop, and does so through the main dispatch queue, because tao holds a lock while it handles its own events and needs it again to shut down. A log-out therefore waits for a recording to be saved, for as long as macOS allows. **Quit When Saved** replies no, so that the app can be used during a long export; a log-out is then cancelled.
- An update stops a running recording when it is chosen. One started while the update downloads is left to end by itself (`finish_before_update`), and only then are new ones refused and the update installed. Then the windows save. Both come before the installer runs, because on Windows the installer ends the process. A failed update allows recordings again (`stay_open`).
- On Linux, `SIGTERM`, which a log-out sends, finishes the recording, lets the windows save and then ends the app (`finish_on_sigterm`). Exports are cancelled without asking, as nobody may be there to answer. What a log-out does not wait for is finished at the next start, as after a crash: see [When Grab-it ends first](#when-grab-it-ends-first).
- A crash can still leave `.exporting.mp4` and `.muxing.mp4` files. Rescans skip them, and `library::remove_unfinished` deletes them at launch once they have not changed for an hour, as another copy of Grab-it may be writing to the same folder. A file with a Library row or sidecars of its own is a recording that was given such a name, so it is kept, and renaming refuses those endings.

## Windows around a recording

All three windows are borderless, see-through, always on top and never focused, so they do not take the keyboard from what is recorded. Their pages pin `color-scheme: light`, because a dark scheme makes the browser paint the page behind the root. `capabilities/floating.json` grants them dragging and events.

| Window | In the recording? |
| --- | --- |
| `record-bar`, `record-frame` | No. They set `content_protected`, which Windows and macOS honour. X11 has no equivalent. |
| `webcam` | Yes. It is recorded as part of the screen, so it must never be content-protected. |

ScreenCaptureKit ignores `content_protected` from macOS 15 on, so there the filter also names the app's own protected windows (`protected_windows`), found by their sharing state. The bubble is not protected, so it stays in.

GTK keeps a window that may not be resized at the size it was built with, and makes it at least 200 px each way. The outline and bubble are therefore built at their final size, and all three are resizable on Linux, with a smallest size of 1 px, so that the bubble in a small area is not pushed out of it.

On Linux the outline, toolbar and bubble can be in the recording from its first frame. `App.css` gives every page a solid background until React has run, so `index.html` makes these three see-through before the styles load. Without that the whole recorded area is white for a moment, and with no countdown that moment is recorded.

### Without a compositor

An X11 desktop shows see-through windows only while a compositing manager runs. Without one, as in plain i3 or Openbox, every see-through pixel is black, so the outline would black out what is being recorded. `compositor::is_running` asks whether anyone owns `_NET_WM_CM_S<screen>`, and is always true on Windows, macOS and Wayland. Without one:

- The outline's window is cut to its lines, and to the number's disc during the countdown, with an X Shape region (`Outline::strips`). The measurements in `record_frame.rs` must match `recordframe.css`. The window stays empty until its page has loaded, or it would show as a white block, and the page draws a solid edge instead of a dashed one (`solid=1`). `hide_number` cuts the disc away, so that nothing covers the area at the first frame.
- The toolbar's page is opened with `?solid=1`, which gives it no margin, no shadow and a solid background, and its window is cut to the pill and to the menu or tip beside it (`shape_of`). The page sends their place with `record_bar_fit`. Until then the window is empty, or it would show as a black box while the page loads.
- The webcam bubble is cut to its shape in the same way (`bubble_strips`), without its shadow, as it is part of the recording.
- The Quick Access card is cut to its rounded corners (`compositor::rounded`). With a compositor its window is see-through instead (`?clear=1`), which gives smooth corners. On Windows and macOS the system rounds the window.

It is asked when each window is made, so a compositor started later counts for the next recording. The card's window is kept, so it asks again at each size, in case the compositor has gone.

A compositor can also stop during a recording, which would turn the recorded area black:

- The outline's window is cut to its lines under a compositor too, from the moment the countdown's number goes. No change has to be noticed, so not one frame is black.
- The bubble is cut when GTK reports the change (`cut_while_absent`), and whole again once a compositor is back.

### Toolbar

- `BarStatus` is the single source of what the toolbar shows. It goes out through `record_bar_status` and the `record-bar-status` event. The pages subscribe first and read afterwards, so a change in between is not missed.
- The page measures its pill and calls `record_bar_fit`. The window is fitted to the pill, plus the menu or tip while one shows, because see-through areas still take clicks. `EDGE` in `RecordBar.tsx` and in `record_bar.rs` must match the padding of `.recordbar`. It measures again when its fonts have loaded, because the pill gets narrower then.
- Shadows have to end inside that margin, or the window's edge cuts them off in a rectangle. The same goes for the 8 points around the step capture, scrolling capture and timer bars.
- `accept_first_mouse` is on because macOS would otherwise spend the first click on activating the window, and Stop would need two.
- Where it was left is saved per display in `record-bar.json` in the app data directory: `{ "lastDisplay": "<name>", "spots": { "<name>": { "corner": "topLeft", "dx": 20.0, "dy": 12.0 } } }`. The distances are in points from the nearest corner of the work area, so a spot survives a resolution change. Displays are keyed by name, which survives plugging them in in another order.
- It opens on the display it was last left on, else on the one being recorded, clamped into the work area. On X11, where it would be recorded, `clear_of` moves it just outside the recorded area when there is room, above or below before beside it, so that a wider pill does not change sides.
- The pill changes size as the phase and buttons change. `Home` keeps where the toolbar belongs (display, saved spot, recorded area), and every fit places it again from there, so it stays centred and off the area. Once it has been dragged, it grows from the nearest corner instead. The size last measured is forgotten when the window closes, or the next recording would open centred on the narrow Saving… pill.
- The see-through margin may reach over the recorded area, but the pill may not. `within(edge)` leaves the margin out where the two are compared.
- The menu and tips open on the side with room that is not recorded (`side_for`). When neither side is free, a tip is not shown, because on X11 it would be in the video. The menu tries two columns first, which need half the height, and opens over the area only if that does not fit either (`overArea`), because it was asked for.
- A menu or tip that opens upward grows the window at its top, so the pill moves inside the window. The page guesses the side first (`inLowerHalf`) and lines its content up with the bottom, so the pill stays put when the window grows. The answer of `record_bar_fit` corrects a wrong guess. On X11 `move_and_resize` does both in one request; in two, the pill leaves the pointer for a moment.
- After the window has moved under a resting pointer, WebKit repeats the pointer's last place in the window, which is then wrong, and no real event follows. `underPointer` works it out again from the event's place on the screen. Without that, a tip that opens upward closes itself at once. A tip also outlives a `mouseleave` by 250 ms, because the window's move can send a leave and an enter.
- The menu closes when the pointer has been away for 1.5 s (`useAway.ts`), because the window never has the keyboard and hears no click elsewhere. It stays while Restart or Discard waits for its second click, for 5 s, and while it is used from the keyboard. A click with no pointer behind it (`detail` 0), as from a screen reader, counts as the keyboard.
- Tips are drawn by the page (`useTip.ts`), because a native one covers the recorded area and keeps its old text while the button changes. They name a shortcut only when it is registered.
- The window never has the keyboard, so the page's own keys work only if the system gives it focus anyway. Do not promise them anywhere.
- The dot fades in steps and the clock ticks once a second (`useBarStatus.ts`), because every repaint of a see-through window costs the CPU for as long as the recording lasts.
- A move within 300 ms of `place`, or to a position that `place` chose, counts as Grab-it's own and is not saved. The time alone is not enough, because a busy computer reports the window's first move later than that. A drag is saved once the window has been still for 400 ms.
- macOS gives each display's frame in pixels at that display's own scale, so frames of displays with different scales overlap in pixels. Compare displays in points there (`display_in_points`, `pointer_on`). Windows and Linux use one space of pixels.

### Outline

- The window is the recorded area grown by 6 points, and the page draws only in that margin, so the outline stays out of the video even on X11.
- A picked window's outline is rounded only where the outline is left out of the recording (`protected=1`), because a rounded edge bends into the recorded area. Elsewhere it is square.
- A whole display has no margin, so its corner brackets sit on the area itself. On Linux they go when the countdown ends. `shape_for` treats any rectangle that covers the whole image as a display, because Window and Screen reach the backend as plain rectangles.
- The countdown number sits inside the area, so it must be gone before the first frame.
- `set_ignore_cursor_events` is called after `show`, because GTK applies it to the window the system has made by then. On Linux it is called again once the page has loaded: a window manager that was still wrapping the window in a frame misses the first call, and the frame then takes every click in the recorded area.

### Setup toolbar

Record shows a setup toolbar in the capture overlay; Capture & record… shows the same `RecordOptionsFields` in its own toolbar. The overlay itself is in [capture.md](capture.md).

- Region, Window and Screen all send a region selection to `overlay_finish`. Only the outline's shape uses `recording.source`.
- Each choice is saved to `recording` settings at once (`set_recording`), so Settings and the next recording follow it. `set_recording` writes the whole section, so every display's toolbar reads it again on `settings-changed`; an old copy would undo what was chosen on another display.
- The setup and recording toolbars share one spot per display. `OverlayInfo::bar_centre` gives the setup toolbar its place, and `record_bar_remember` saves where it was dragged.
- Record is dimmed with `aria-disabled` rather than `disabled`, so its tooltip can still say what to pick first.
- The press that closes an open list is swallowed (`swallowClick`), or the overlay would let go of the held selection.
- The level meter opens the chosen microphone while the toolbar shows and the format is MP4. What it hears goes to a scratch WAV that is deleted when it stops. Each start has an `owner`, because every display's page can start one and must stop only its own; `SetupListener` drops a start that lands after a newer start or stop. `overlay::dismiss` stops it whatever the page does.
- `known_cameras` lists the cameras from `cameras.json` (`[{ "id", "name" }]`, app data directory), so opening setup never turns a camera on. Webviews name cameras only once one has been opened, so the list is saved only when every camera had a name.

## Grabbing frames

`frames::open` picks the fastest source and falls back on failure. Every source reports where the pointer was, whether or not it draws it. Frames keep the platform's byte order (`NativeFrame`, BGRA nearly everywhere) to avoid a channel swap on each frame.

| Platform | Order tried |
| --- | --- |
| X11 | MIT-SHM, then `GetImage` on a kept connection, then on a new one each time |
| Windows | DXGI desktop duplication, then GDI through xcap |
| macOS | ScreenCaptureKit `SCStream` (12.3 and later), then `AVCaptureScreenInput`, then `SCScreenshotManager` (14 and later), then xcap |

Windows and macOS sources number their frames. `NativeGrab::Unchanged` lets the recorder write the last converted frame again without copying it. The recorder asks for this only when neither the last frame nor this one has a ring or label drawn in it. On X11 `ShmSource` asks XDamage first, and then compares what it read with the last read, which costs far less than converting it.

**X11**

- MIT-SHM needs a local display, and `GRAB_IT_DISABLE_X11_SHM` turns it off to test the fallbacks. [Capture](capture.md) explains both.
- `prepare_for` attaches the segment before recording starts, so that a refusal falls back in time.
- Segments prefer the file descriptor passing of MIT-SHM 1.2, with SysV shared memory as the fallback. A SysV segment is marked `IPC_RMID` only after the server has attached (`.check()`), so the kernel frees it even if the app crashes.
- Two segments take turns. The last read stays in one while the next goes into the other, and the two are compared where they are. An unchanged read keeps its generation number, provided the pointer has the same place and shape (`Pointer::serial`).
- `x11_damage::Watch` asks the X server, before each read, whether anything was drawn on the recorded rectangle since the last time. If nothing was, the read is skipped. The question empties the list before the read, on the same connection, so a change drawn between the two is in the picture and is also reported again: it can cost a needless read, but it cannot be lost.
- Some drivers draw without telling XDamage. The area is therefore read and compared every 200 ms whatever XDamage says. If that finds a change that was not reported, XDamage is not used again until Grab-it restarts, and every frame is compared as before. The same happens where the extension is missing or fails.
- `FrameSource::recycle` gives a frame's memory back once it is converted, so that 8 MB are not allocated and cleared for every frame.
- `ShmSource` watches RandR events. A monitor that moved is followed. One that shrank or was unplugged is not read again until its bounds are known, or a neighbour could be recorded in its place. Any other error switches to plain `GetImage` for the rest.

**Windows**

- Duplication sends a frame only when the screen changes. The newest frame is reused until then, and GDI stands in until the first arrives.
- GDI also takes over when duplication is lost (a full-screen app, a UAC prompt, the lock screen) or sends anything but 8-bit BGRA. The duplication's own thread then tries to open it again every 2 seconds (`keep_open`), so that the rest is not recorded the slow way. It does so only while the monitor is where it was and as large. GDI usually fails during a UAC prompt as well, and `Lasting` then opens a new source, whose duplication may open later (`open_when_ready`).
- Over Remote Desktop, duplication may not open at all. A recording that starts so stays with GDI.
- Duplication hands over a rotated monitor unrotated, so `crop_rotated` turns the pixels to the way the monitor is seen.
- A duplication that opens after `OPEN_TIMEOUT` is told to close at once, or it would hold the output until the app quits.
- The pointer is drawn with `DrawIconEx`, which gets inverting pointers such as the I-beam right.

**macOS**

- ScreenCaptureKit is linked weakly in `build.rs`, because it does not exist before macOS 12.3 and the app must still start there. Check `stream_available`, `screenshot_available` or `system_available` before any call.
- `SCStreamConfiguration.sourceRect` measures from the display's top-left corner; `AVCaptureScreenInput.cropRect` measures from the bottom-left. Both are in points.
- Only samples with the status Complete carry new pixels. Idle and blank ones are ignored.
- The pointer position is scaled to the size of the delivered frame, which can differ slightly from the area asked for.

Scrolling capture uses the same sources. It needs `settle` (wait until a source gives its own frames, not a fallback's), `hides_pointer` (false for `AVCaptureScreenInput`, which draws the pointer into some frames whatever it is told) and `open_synchronous` (every grab is a new image, for use just after hiding a window).

## MP4

- `FrameConverter` scales and converts each frame in one pass to the encoder's own 4:2:0 format, and ffmpeg only encodes. This sends far fewer bytes down the pipe than RGBA. If the piped format or size stops matching the encoder's, `encode_args` adds a scale or format filter and that saving is lost.
- `pixel_rows.rs` converts blocks of 32 pixels in plain loops that the compiler turns into vector instructions. On x86-64 the same loops are also built for AVX2, chosen when the computer has it; that call is the only `unsafe` part. It runs on the recording thread: spreading a frame over all cores took as long and several times the CPU.
- `size` is `standard` (at most 1920 px wide) or `full` (at most 3840 px, which every H.264 decoder can be expected to play), and both sides are even, as 4:2:0 needs. An odd last row or column is trimmed rather than scaled. Colours are BT.709 limited range, and the file is tagged so: players guess the matrix of an untagged file from its size, and guess differently.
- The bitrate is `bits_per_pixel` × pixels × fps: 0.05, 0.1 or 0.2 for low, medium or high quality. There is a keyframe every two seconds for seeking. While recording, ffmpeg writes the MP4 in fragments; the finished file has one index at the front (see below).
- Hardware encoders refuse small pictures (NVENC below about 145 px wide), so when either side is under 256 px `Encoder::for_size` takes a software encoder if ffmpeg has one that works. The bitrate never goes below 64 kb/s, which an encoder needs to open at all.
- `libx264` runs with `-preset veryfast`, because its default cannot keep up with 1080p at 60 fps.
- ffmpeg's stderr is always read on its own thread, or it would fill up and block ffmpeg.

`Pacer` keeps the frame rate constant. A slow grab repeats the previous frame for each frame time that went by, up to half a second of repeats, and Stop is checked between them. Frame times further behind than that are dropped, so that a fresh frame is always grabbed soon after ffmpeg falls behind or the computer sleeps. The video is then shorter than the recording took. Each dropped stretch, and each pause, is kept as a `Gap` and cut out of the sound. When more than 2% of the recording went missing this way, and at least half a second, the card says how much and what to try (`too_slow_note`). A single jump of more than ten seconds is taken for a computer that slept, and is not counted.

There is no time limit.

Finishing has no time limit either, only a stall limit (`Limit::Stalled`), because adding sound to an hour of video takes minutes. ffmpeg is ended once its output file has had no new size or time for 60 seconds. The limit grows with the file, by a second for every 4 MB, because `+faststart` rewrites the copy in place without changing its size and some file systems report the new time late.

ffmpeg can also stop answering while it is being fed, and a write to its pipe then never returns. Frames are therefore written by a thread of their own (`Feeder`), which gives the same buffer back. `write_raw` waits 60 seconds for it, or until a cancelled export aborts it. ffmpeg is then ended, and what it wrote is kept as after any other failure. A process that hangs on a lost network share cannot even be killed, so every wait after a kill has a limit too, and the file's state is read on a thread (`FileWatch`) that can be left behind. An export waits five minutes for the next frame it reads, as a clip with few keyframes can take long to seek in.

### When writing fails

An ordinary MP4 is unreadable until its index is written at the very end. A full disk, or an ffmpeg the system killed, would therefore cost the whole recording.

- `Video::start_recording` writes a fragment for each keyframe, so the file plays at any moment up to its last fragment. At most the last few seconds are lost. `delay_moov` writes the first header late enough to hold the delay of an encoder with B-frames; with `empty_moov` alone, such a video starts late. `-flush_packets` writes each fragment out at once: ffmpeg otherwise holds back 32 KB, which is half a minute or more of a small area that does not move. Exports still use `Video::start`.
- Adding the sound copies the video into an ordinary MP4 with `+faststart`. Without sound, `ffmpeg::join_fragments` does the same. The packets and their times are those ffmpeg would have written without fragments, and the encoder and the processor do the same work. What it costs is room for a second copy, which sound always needed. If that copy fails, the recording stays in fragments, which the players, ffmpeg and the video editor read as well.
- The header of a file in fragments does not say how long it is, and WebKitGTK then takes only the fragments it has read so far as the length. So when the recording stays in fragments, `fragments::write_length` writes the length into `mvhd`, in place, which needs no space on the disk. It writes nothing unless the file is in fragments, has one `mvhd` of a known version and has no length yet. `mdhd` must stay at zero: AVFoundation adds the fragments to it and shows twice the length. GStreamer reads only `mvhd`.
- If the sound cannot be added because the disk is full, the card says so instead of showing ffmpeg's own words (`why_sound_was_not_added`). ffmpeg does not always name the reason, and the unfinished copy is gone by then, so less free space than the copy needs counts as full too.
- After a failure, `fragments::keep_whole` cuts the file after its last whole fragment, in place, because a full disk has no room for a copy. The frames it counts give the length for the sound, the pointer sidecar and the Library.
- `Room` looks at the free space once a second and ends the recording while there is room for ten more seconds and, with sound, for the second copy. Otherwise the video would be kept but its sound lost. It does nothing on a disk that is too small from the start. On macOS the space the system can free counts as free (`can_be_freed`).
- Other ways were ruled out. An index written as it goes (`hybrid_fragmented`) needs ffmpeg 7.1, and the oldest accepted is 4.4. Repairing a file without an index needs the encoder's settings and the frame sizes, which are lost with it. Watching the free space does not help when ffmpeg is killed.
- A GIF plays without an end. After a failed write, `keep_whole_frames` cuts it after its last whole frame and ends it there.

## GIF

A GIF is encoded in Grab-it at about ten frames a second, at most 1280 px wide, silent and without sidecars, and stops after 60 seconds. Identical consecutive frames become one frame with a longer delay. A pause does not count towards the limit, or towards how long a frame shows. Nor does a stretch of ten seconds or more in which the recorder did not run at all, because the computer slept (`Awake`). Only the clock of Windows goes on during a sleep.

`GifWriter` stores only what changed:

- The first frame is whole and opaque, and its palette is the GIF's global one. Each later frame is cropped to the changed pixels, has the unchanged ones inside that box transparent, and is drawn over the last (`DisposalMethod::Keep`). A still part of the picture is therefore stored once and cannot shimmer.
- A palette holds the most common colours exactly, so flat backgrounds and text keep theirs, and NeuQuant picks the rest. One index is kept for transparent.
- A frame uses the global palette while its colours fit about as well as the first frame's did, then the last palette of its own, and gets a new one only when neither fits.
- A delay is in hundredths of a second. What rounding leaves over is carried to the next frame, so the GIF lasts as long as the recording. No delay is under two hundredths, which browsers would slow down to ten.

## Sound

Each source is written to its own 16-bit PCM WAV in the temporary folder, noting when its first sample was heard. Only the user may read it (`create_private`), as the folder can be shared with other accounts. The WAVs are deleted once the recording is done.

| | Microphone | System sound |
| --- | --- | --- |
| Linux | ffmpeg's PulseAudio input, 48 kHz mono | The same, from `@DEFAULT_MONITOR@`, stereo |
| Windows | cpal (WASAPI) | cpal, opening the default output for input (loopback) |
| macOS | cpal (Core Audio) | `SCStream` with sound (macOS 13 and later) |

- A Mac without a microphone names device 0 as its default input, and cpal cannot format a device whose name it cannot read. `label` returns nothing for it, where `to_string` would panic.
- On Linux, PipeWire's Pulse server answers ffmpeg's PulseAudio input too. The microphone list is empty until ffmpeg is ready. `recording_microphones` returns a `note` beside the list, which says in plain words why it is empty; ffmpeg's own error goes to the log.
- When a source goes away, PulseAudio and PipeWire move ffmpeg's stream to the default source without telling it, and with no microphone left that is the speakers' monitor. `-sources pulse` is therefore asked at the start, every two seconds and when the recording stops (`Microphone::check`). Once a chosen microphone is no longer listed, or none is for the default one, the microphone is lost, and what came in since the last good check is cut from the WAV. The default microphone may change to another one, as the system's own choice does. An answer that lists no sources at all proves nothing, so the recording goes on.
- The macOS stream has to capture the display as well, so it asks for a 2×2 picture once a second and throws it away. It leaves out Grab-it's own sound. When macOS ends the stream, as it may when a display is unplugged, its delegate marks the sound as lost, because silence alone would pass for a computer that plays nothing.
- Sound capture starts before the first grab, so it covers the first frame. `audio::offset` is the gap between the first frame and the first sample. A negative one is cut with `-ss`, a positive one becomes silence with `adelay`.
- WASAPI loopback sends nothing while nothing plays. When system sound arrives more than 100 ms later than the samples account for, and is still that late a second later, the stretch is noted as a hole. Sound that was only held up arrives faster than it plays until it has caught up (`note_lateness`); silence put before it would leave the rest late. `Captured::cut` writes the silence afterwards, after removing the video's gaps, so an hour of sleep is never written to disk. The microphone sends silence itself, so a late chunk of it is only late, and is not padded.
- On Windows the buffers of a microphone say when they were captured, on a clock that also runs while the computer sleeps. Where one starts more than 5 ms after the last one ended, WASAPI dropped sound or the computer slept, and the stretch becomes a hole too. Without that, short losses on a busy computer would add up and move the narration ahead of the picture. Some drivers give a wrong time, so a hole is never longer than the sound is late by when it arrived.
- Loopback hands over every channel of the output. 5.1 and 7.1 are mixed down to stereo (`surround_to_stereo`), because film speech is mostly in the centre channel: the centre and the surround channels go in 3 dB down and the subwoofer is left out. The front channels keep their level, so that plain stereo is no quieter on such an output, and a loud film can clip. cpal does not say which speaker a channel is, so for any other number the first two are kept.
- Muting writes silence, so the track keeps its length. The sound also keeps recording to the WAV during a pause, and that stretch is cut out as a gap.
- When a WAV can no longer be written, as in a full temporary folder, what is on the disk is cut to whole samples and kept (`Sink::stop_writing`), and that source counts as lost. Cutting the sound to the video needs room for a second copy. Where the temporary folder has none, the copy goes into the save folder until it is muxed (`cut_copy`).
- A WAV's size field is 32 bits and saturates at 4 GiB, about six hours of 48 kHz stereo.

When the recording stops, `ffmpeg::add_audio` muxes the sound into the MP4 as one AAC track and copies the video as it is. Two sources are brought to 48 kHz stereo and mixed with `normalize=0`, so each keeps its level. The result is padded or cut to the video's length, and written to `<name>.muxing.mp4`, which replaces the MP4 only once it is finished.

A sound counts as lost when its stream fails for good, when its file can no longer be written, or when ffmpeg ends by itself on Linux, as it does when the sound server restarts. A microphone is also lost when it is no longer listed on Linux, or when nothing has arrived for 3 seconds (`Sound::lost`); system sound that sends nothing may only be silent. On Windows a new default device is not such a failure: Windows moves the stream to it, but cpal reports a bare `StreamInvalidated` (`goes_on`). One that carries a message did end the stream. Whether a loopback stream is moved as well is not documented, so system sound still counts as cut short. The toolbar then shows it as disconnected (`BarStatus::microphone_lost`, `system_lost`), what was heard is kept, and the card names every source of which only part was recorded (`partial_note`). Recording does not start again with a new sound server.

Sound never fails a recording. A source that is refused, cannot start or sends nothing is left out, a failed mux leaves the video silent, and the card says which sound is missing and why (`final_note`).

To check the result, `ffprobe -v error -show_entries stream=codec_name,duration <name>.mp4` should list one `aac` stream about as long as the `h264` one. The sound sidecar lists one for each source.

### When Grab-it ends first

After a crash, a power cut or a log-out that did not wait, the video is whole up to its last fragment, but its sound is still in the WAVs. What is needed to add it is therefore noted while recording, in `unfinished-recordings/<name>-<pid>.jsonl` in the app data directory:

- The first line names the video, its frame rate and each WAV. Later lines add what is only known as the recording goes on: when each source was first heard, the gaps and the holes. Lines are only added, so a line cut short by the crash costs only itself. `Journal` removes the file when the recording ends by itself.
- The file is locked while it is written, so that another copy of Grab-it leaves a running recording alone.
- `finish_left_behind` runs once ffmpeg is ready, and leaves a recording that is open in an editor or being exported for the next start. It cuts the video after its last whole fragment, adds the sound as usual, keeps the file's date, as the Library sorts by it, and writes a pointer sidecar without positions, so that the video editor knows what is in the sound sidecar. The cut sound is a copy, because a second try must start from the original. If there is no room for the copy, it is also tried again later.
- A recording that was deleted takes its sound with it. If its folder is not there, or adding fails, it is tried again at each start for a week.
- `clear_abandoned` removes what no such file mentions and has not changed for an hour, such as the sound that older versions left behind.

### Noise removal

`removeNoise` runs ffmpeg's `arnndn` filter (RNNoise) on the microphone alone. System sound and the sound sidecar are never filtered.

- The filter goes before the delay and padding, so that silence is not run through the model.
- `arnndn` works on blocks of 480 samples at 48 kHz and reads past the end of a shorter last one, which fails the mux or ends the sound with a bang. `ffmpeg::noise_filter`, which recordings and exports share, therefore brings the sound to 48 kHz and fills up the last block with silence first. The up to 10 ms that adds is cut off by the length set afterwards.
- The model's path is escaped twice (`escape_filter_value`), once for the option and once for the filter graph, because a Windows path holds `\` and `:`.
- If the filtered mux fails, as with an ffmpeg older than 4.3, which has no `arnndn`, the sound is muxed again unfiltered. `removeNoise` in the sidecar is therefore written only when the filter ran.
- The model is `src-tauri/noise-models/bd.rnnn`, with its source in `LICENSE.md` beside it. Its SHA-256 is pinned in `noise.rs` tests and in that file. `.gitattributes` marks it `-text`, because changed line endings on Windows would break the checksum.

## Sidecars

An MP4 has these beside it. A GIF has none. Compatibility rules are in [saved-data.md](../standards/saved-data.md).

**`<name>.cursor.json`** says where the pointer was, drawn or not, for later zooms:

```json
{ "version": 1, "width": 1920, "height": 1080, "fps": 60, "positions": [[812, 433], [815, 431], null], "audio": ["microphone", "system"], "removeNoise": true }
```

- `width` and `height` are the video's, not the grabbed area's.
- `positions` has one entry for every frame of the video, repeats included: the pointer's hot spot in the video's pixels. It may lie outside the frame, and is `null` where it could not be told.
- `audio` lists the sources in the MP4's sound, in the order of the sound sidecar's streams. It is empty when the video is silent, and absent in older recordings.
- `removeNoise` is present only when it is `true`.

**`<name>.sound.m4a`** keeps each source unmixed, unfiltered and unresampled, lined up with the video: stream `a:0` is the microphone, `a:1` the system sound. It is written only when the microphone was recorded and the mux succeeded. It is written from the WAVs in parallel with the mux; if writing it fails, that is only logged.

A new kind of sidecar must be added to `library::extra_files` (rename, duplicate, delete, cleanup), `record::remove_recording` (discard), and the sibling list in `SaveDestination::reserve` (so a new file never takes a name whose sidecars exist).

## Clicks and keystrokes

These are drawn into each frame after the pointer and before encoding, so they need no window on screen.

- `rdev::listen` never returns and can run only once in a process. The first recording that wants it starts its thread, and the thread lives as long as the app. A recording connects with `input::Capture` and disconnects by dropping it; in between, events go nowhere.
- rdev is pinned to a commit on its main branch. Its last release looks up key names on the event tap's own thread, which macOS 14 aborts.
- rdev reports where a key is, not what is printed on it, except on Windows. `keyboard_layout` therefore asks the layout in use for the character the key gives without modifiers: XKB on X11, `UCKeyTranslate` on macOS, and `MapVirtualKeyExW` for the punctuation keys on Windows. macOS allows the layout to be read only on the main thread, so it is read there when a recording starts and after each key is let go, without waiting for it.
- The number row keeps its digits, as shortcuts are written with them. The table in `KeyStyle` names every other key, and the letters too when the layout's character is not in the font, as with Cyrillic.
- Windows sends a left Ctrl just before AltGr. A Ctrl first pressed that close to it is dropped and the label says `AltGr`; a Ctrl that is held and repeating is not. On X11 the right Alt key is AltGr only when the layout says so.
- The font in `src-tauri/fonts/` is cut down to printable ASCII, Latin-1, Latin Extended-A, accents, the euro, the arrows and the macOS key symbols, so a new label must use only those.
- **Passwords**: on macOS no key is kept while secure input is on, as it is in a password field. Modifiers are still followed, so that the next label is right. Windows and X11 cannot tell, and the setting's hint says so.
- **Show clicks** and **Show keystrokes** are followed while recording (`Hidden`), so that turning one off also removes what is on the next frame. Turning one on works only if the recording started with it, as it may need a permission.
- A ring is drawn where the pointer was in the first frame after the click, not where rdev says, so it is in the frame's own pixels on every platform.
- Characters typed within a second of each other join into one label, at most 24 long (`InputKind::Typed`). A shortcut, a click or a pause ends the run.
- The label is rasterised once and reused until its text changes, rather than 60 times a second.
- If input cannot be watched, the recording goes ahead without it. The card says so only when macOS refused the permission.

## Webcam

The bubble is an ordinary window over the recorded area, so it is recorded with the screen and there is no separate camera track. `page_url` puts every option in the page's hash (`#/webcam?shape=…&mirror=0&camera=…&background=…`).

- `SHADOW_ROOM` in `webcam.rs` (24 points) and the inset of `.webcam` in `webcam.css` must match. The shadow has to end inside that room, or the window's edge cuts it off. The outlines in `shapes.ts` are drawn for the shares in `proportions`, so change those together too.
- The blob's outlines must use the same sequence of path commands, or the animation cannot blend them.
- The video has its own `clip-path` as well as its parent's, because WebView2 can draw a video in a separate layer that the parent's clip does not reach. A mirrored video needs a mirrored clip.
- The video fades in 150 ms after it starts playing, while the exposure settles. A camera that will not start shows why in the bubble, and the recording goes ahead. One that is unplugged (its track's `ended` event) says so, and is opened again by its own id when the devices change, so the bubble never switches to another camera by itself.
- **Webcam** opens the bubble on a thread of its own, which can take longer than the recording lasts. `webcam_turn` lets only one thread open or close it at a time, and `show_webcam` does nothing once its recording is no longer the current one. The end of a recording takes the same turn (`no_longer_current`), so the bubble never outlives its recording or closes the next one's.
- `allow_camera` grants the camera, and nothing else, to the `webcam`, `main` and overlay windows. The last two need it to list cameras by name. `enable_media_streams` turns media streams on in WebKitGTK and reloads the page, because the setting is read as a page loads.
- On Linux, WebKitGTK reads the camera through GStreamer, so its PipeWire or V4L2 plugins must be installed.

### Background

With Blur or Colour, `background.ts` sends each frame as 256×256 RGBA to the `webcam_segment` byte command and gets back a mask of one byte a pixel. No frame leaves the computer.

- One frame is segmented at a time and the rest are skipped, so a slow computer drops frames rather than slowing the camera.
- The page keeps a full-size copy of the frame it sent and cuts the mask out of that copy, so that the two line up.
- The room is never shown while a background is chosen: the waiting pulse stays until the first mask is drawn. If segmentation then fails, the bubble shows the plain camera for the rest of the recording.
- Values under `MIN_PERSON` (0.25) become 0. The model scatters faint values over an empty room, which would show the sharp camera in specks through the blur.
- A blur fades the video's own edge, so a second blurred copy, scaled up (`.webcam-backing`), fills the rim.
- The model is `segmentation-models/model.onnx`, with its checksum pinned like the noise model's. It is the fp32 file, because the fp16 one does not load in rten 0.24. `GRAB_IT_SEGMENTATION_MODELS` names another directory to load from. A model that fails to load is not tried again until the app restarts.

## Permissions on macOS

| Permission | Asked | If refused |
| --- | --- | --- |
| Screen Recording | Before the overlay opens | No recording |
| Microphone | At the start of a recording that uses it, waiting up to 120 s for the answer | Recorded without the microphone |
| Input Monitoring | At the start of a recording with clicks or keys | Recorded without them |
| Camera | When a page first opens the camera | The bubble says "Camera not allowed" |

The reasons macOS shows for the microphone and camera are in `src-tauri/Info.plist`. Tauri signs with the hardened runtime, so `src-tauri/Entitlements.plist` must keep the camera and audio-input entitlements: without them macOS refuses both and never asks.

## Finding ffmpeg

ffmpeg is not bundled. `ffmpeg::prepare_in_background` gets it ready at launch when recordings are MP4, when MP4 is chosen, on Retry, or when a feature that needs it finds it missing (an MP4 recording, transcription, waveforms, the video editor, agent commands). The builds, their licence and how to move the pin are in [releases.md](../releases.md).

1. `GRAB_IT_FFMPEG` names the one to use, and nothing else is tried.
2. Otherwise every ffmpeg on the computer is tried: `PATH`, then where package managers put it (`system_dirs`). The second step is needed because an app opened from the Dock, Finder or Start menu often lacks those directories on its `PATH`. Relative `PATH` entries are ignored.
3. Then the copy downloaded earlier to `ffmpeg/` in the app data directory. If it fails the checks below, the next step replaces it. It is not deleted first: a full temporary folder fails the checks too, and without a network there would be no ffmpeg left.
4. Then this platform's build is downloaded. macOS has none, so Settings shows `brew install ffmpeg` and Retry.

- The download is checked against the SHA-256 compiled into `ffmpeg.rs`. It is unpacked beside its target and renamed into place only after the checksum matched, so a damaged download is never taken for ffmpeg. Quitting ends a download at once, so `ffmpeg::start` removes the partial files of the last run.
- Every network phase gives up after 30 s without progress, so a stalled connection becomes a failure that can be retried.
- An encoder counts as working only once it has encoded a real frame, with a 10 s limit in case a driver hangs. The probe frame is 256×256, above every hardware encoder's minimum.
- It must also mix two sounds into that frame with the filters `add_audio` uses. ffmpeg older than 4.4 lacks `amix`'s `normalize` and would save every recording silent, so it is passed over like one without an encoder. That check is tried twice, because a refused download is fetched again and one failure may only mean a busy computer.
- `candidates` lists hardware encoders first (VideoToolbox; NVENC, Quick Sync, AMF and Media Foundation; NVENC and VA-API), then `libx264`, then `libopenh264`. x264 is GPL, so the LGPL builds that Grab-it downloads leave it out and use OpenH264.
- The first ffmpeg that passes both is kept until Grab-it quits. The Library is then rescanned, to fill in what it could not read before.

To try a particular one:

```sh
GRAB_IT_FFMPEG=/path/to/ffmpeg npm run tauri dev -- -- -- --open record
```

## Recordings in the Library

The Library itself is in [library.md](library.md). Recordings are rows in the same table, and differ from captures in these ways:

- `kind` is `video` for an MP4 and `gif` for a GIF. `duration_ms` comes from the recorder, else from what `ffmpeg -i` prints. A row found before ffmpeg was ready has no length or size, and a later scan with less information never erases what is known.
- A rescan finds recordings in `recordings/` and its direct `YYYY-MM` folders, whatever the save settings are now.
- They are never read by OCR or described: `insert_prepared` stores them as read, with no text, and skipped.
- Thumbnails are in `recordings/thumbs/`, with the same `YYYY-MM` folders, and are made when first shown. An MP4's is a frame from one second in, or halfway through a shorter one, so that it is rarely blank. It needs ffmpeg, and waits up to 30 s while ffmpeg is being prepared.
- An MP4 opens in the video editor. A GIF has no editor and opens in the system's player.
