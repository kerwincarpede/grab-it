---
title: The recording toolbar
description: Mute, pause, stop, restart or discard a recording, and move the toolbar out of the way.
sidebar:
  order: 3
---

While you record, a small toolbar floats over the screen. On Windows and macOS it's left out of the video, so it never shows in your recording.

![The recording toolbar: grip, time, microphone level, Pause, the More menu and Stop.](../../../assets/recording/toolbar.png)

From left to right it shows:

- a pulsing red dot, **Recording** and the time recorded so far (a GIF also shows its one-minute limit, like `00:12 / 01:00`),
- a small level meter and the microphone button, when you record a microphone,
- **Pause**,
- **⋯**, which opens the menu,
- and a red **Stop**.

Rest the pointer on a button to see what it does, and its shortcut if it has one. On Linux (X11) no tip shows where it would end up in the video.

## From the keyboard

Two shortcuts work in any app while you record, so you never have to reach for the toolbar:

| Action | Windows & Linux | macOS |
| --- | --- | --- |
| Pause or resume; during the countdown, start at once | `Alt + Shift + P` | `⌃ ⌘ P` |
| Stop and save | `Alt + Shift + S` | `⌃ ⌘ S` |

Grab-it takes these keys only while a recording runs and gives them back when it ends. Change or clear them in [Settings → Hotkeys](/grab-it/reference/settings/#hotkeys). `Esc` never stops or throws away a recording.

## Mute

Click the microphone to mute it, and again to turn it back on. While it's muted, silence is recorded in its place, so the video and its sound stay in step. The meter before it shows how loud the microphone is, so you can tell it's working. If the microphone is disconnected, the button turns red and can't be pressed; what it recorded until then is kept. On Linux that can take two seconds to show, and up to two seconds before it are left out.

When you record the system sound but no microphone, the button mutes the system sound instead. The [menu](#the-menu) mutes either one.

If the system sound is cut off, for example because the sound server on Linux restarts, a red speaker button that can't be pressed appears. What was recorded until then is kept, and the rest of the video is without it.

## Pause

Click **Pause** to stop recording for a while, for example while you set up the next step. The dot turns amber and stops pulsing, **Recording** changes to **Paused**, the time stops and blinks, and **Pause** slides to **Resume**. Nothing is recorded until you click **Resume**, and the time you were paused is left out of the video.

## Stop

Click **Stop** to finish and save the recording. You can also press the [Stop shortcut](#from-the-keyboard) or the Capture & record… shortcut, or choose **Stop recording** in the tray menu. A paused recording stops straight away.

The toolbar shows **Saving…** until the file is done, then the Quick Access card shows the recording. See [Record your screen](/grab-it/recording/record/#stop).

## The menu

Click **⋯** for the rest:

| Item | What it does |
| --- | --- |
| **Microphone** | Turn the microphone on or off. Shown while you record one. |
| **System sound** | Turn the system sound on or off. Shown while you record it. |
| **Webcam** | Show or hide the webcam bubble. It works even if you started without it. |
| **Restart** | Move what you've recorded so far to the Trash and start again on the same area, with the countdown if you have one. What you muted stays muted, and a hidden webcam stays hidden. |
| **Discard** | Stop, and move the recording to the Trash instead of saving it. |
| **Move back to the top** | Put the toolbar back at the top centre of the screen. |

The menu closes when you choose **Restart**, **Discard** or **Move back to the top**, when you click **⋯** again, or once the pointer has been off the toolbar for a second and a half.

Once you've recorded ten seconds or more, **Restart** and **Discard** ask first: click again within five seconds to go ahead. A recording you didn't mean to discard is still in your computer's Trash (the Recycle Bin on Windows). If it can't be moved there, Grab-it keeps it in your Library and tells you.

**Restart** isn't available during the countdown. Once the toolbar says **Saving…**, the menu can't be opened.

## The countdown

With a [countdown](/grab-it/recording/options/#countdown) on, the toolbar shows **Recording in** and the seconds left before the first frame, beside a red ring that empties as each second goes.

- Click **Start now**, or press the [Pause shortcut](#from-the-keyboard), to skip the rest of the countdown and start recording at once.
- Click **✕** (Cancel recording), or press the [Stop shortcut](#from-the-keyboard), to stop without recording anything.

## Move it

Drag the toolbar by any part that isn't a button. Grab-it remembers where you left it on each display, as a distance from the nearest corner, so it stays put when you change the resolution. The next recording opens it on the display you last left it on, if that's still connected, or else on the display you're recording, at the spot saved for it. With no spot saved, it opens at the top centre.

Moving the setup toolbar before you start (by its grip) sets where the recording toolbar opens, too. The grip is there only when Record is started on its own (the tray's **Record** or `--open record`), not from the Capture & record… toolbar.

:::note
On Linux (X11), the toolbar can't be hidden from the recording. If it would sit on the area you're recording, Grab-it keeps it just outside, unless you drag it back in. When you record a whole display there's no outside: drag it to another display, or stop with the shortcut.
:::
