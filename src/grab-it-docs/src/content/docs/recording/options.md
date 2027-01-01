---
title: Recording options
description: Format, microphone, system sound, background noise removal, webcam, clicks, keys and the countdown, on the setup toolbar and in Settings.
sidebar:
  order: 2
---

The recording setup toolbar holds the options you change most, and so does the Capture & record… toolbar while **Record** is on: a microphone button, a camera button and **Recording options**. The microphone and camera are icons, and their tooltips name the choice. **Recording options** opens a panel with the **Format**, **Countdown**, **Microphone** and **Camera**, then switches for **System sound**, **Remove background noise**, **Show clicks** and **Show keystrokes**. A click outside the panel, or `Esc`, only closes it. Every change is saved to **Settings → Recording**, so the next recording starts the same way, and Settings has a few more. If you turn off a sound, the webcam, **Show clicks** or **Show keystrokes** there during the countdown or while you record, it stops at once. Other changes apply to the next recording.

![The recording options: Region, Window or Screen, the format, the microphone, sound, webcam, clicks, keys and countdown.](../../../assets/recording/options-bar.png)

## Format

The **Format** menu, first in **Recording options**, picks what the recording is saved as:

| Choice | What you get |
| --- | --- |
| **MP4 · 30 fps** | The default. Any length, with sound if you want it. |
| **MP4 · 60 fps** | Smoother scrolling and pointer movement, in bigger files. |
| **GIF · silent, 1 min** | An animated GIF at about ten frames a second. No sound, and it stops by itself after one minute. |

Wide recordings are scaled down, keeping their shape, so HiDPI recordings stay a sensible size: a GIF to at most 1280 pixels wide, and an MP4 to at most 1920 pixels wide (with both sides rounded to even numbers, as the video format needs).

To keep small text sharp on a larger display, set **Settings → Recording → Size** to **Full size**. An MP4 is then only scaled down above 3840 pixels wide (4K). It makes bigger files and more work for your computer.

If your computer can't save the frames as fast as they come, some time is left out of the video. The Quick Access card then says how many seconds are missing and what to try, such as **30 fps** or **Up to 1080p**.

An MP4 needs ffmpeg. Grab-it uses one already on your computer, or downloads one in the background (on macOS, Settings asks you to install Homebrew's). Until ffmpeg is ready, a recording is saved as a GIF and its card says why; **Settings → Recording** shows the progress.

**Settings → Recording → Quality** (Low, Medium or High, High by default) sets how sharp an MP4 is, and so how big. It applies to [exports from the video editor](/grab-it/video-editor/export/) too.

## Microphone

The microphone button records your voice with an MP4. Its menu offers:

- **Default**: the input chosen in your system's sound settings, named beside it,
- any microphone connected, by name,
- or **Off**.

While you set up a recording, bars beside the microphone icon, and the **Input** bar at the foot of its menu, show how loud it hears you. Grab-it listens only while the setup toolbar is open and keeps nothing it hears. Where the system can't report a level, no bar shows. If no microphone is found, the menu says why.

A tick marks the current choice in the **Microphone** menu. A GIF is silent, so the chip says **No sound** and can't be changed.

## System sound

The **System sound** switch records what your computer plays, such as a video's sound or a notification. With the microphone on too, both are mixed into the MP4's one sound track, so it plays the same anywhere.

It's offered on Windows, Linux and macOS 13 or later. A GIF is silent, so it's turned off for one.

## Remove background noise

The **Remove background noise** switch cleans fan hum, keyboard clatter and room noise from your microphone, so your voice comes through clearly in a noisy room. It's off by default. Only the microphone is cleaned: system sound is left as it is.

The noise is removed on your computer when the recording is saved, with the [RNNoise](https://github.com/GregorR/rnnoise-models) model that comes with Grab-it, and nothing is sent anywhere. The sound kept apart beside the recording (below) stays as it was heard.

It needs a microphone, so it's turned off with the microphone **Off** and for a GIF. You can also turn it on in **Settings → Recording → Remove background noise**.

## Sound kept apart

Whenever an MP4 is recorded with the microphone, Grab-it also keeps its sound unmixed in a file beside it, named after it with `.sound.m4a` on the end: the microphone, and the system sound when that was recorded too, each on its own and lined up with the video. The [video editor](/grab-it/video-editor/timeline-and-trim/#sound) names them in its status bar. The file is renamed, copied, deleted and cleaned up with its recording.

Recordings made with system sound alone have no such file, since their one track already is that sound. Recordings made before Grab-it kept the sound apart have only their mixed track.

## Webcam

The camera button, beside the microphone button, shows your webcam in a bubble over the recorded area. The bubble is part of the screen, so it's recorded with it. It opens at the bottom-right corner of the area; drag it anywhere while you record. Its menu offers:

- **Default**: the camera your system picks first,
- under **Cameras**, each camera by name,
- or **Off**.

Picking a camera turns the webcam on with it; **Off** turns it off and keeps the camera chosen for next time. A camera chosen before that is no longer connected shows as **Saved camera**, and the bubble uses the default camera instead. If the camera is unplugged while you record, the bubble says so, and shows it again when you plug it back in.

The names come from a list Grab-it remembers, so opening the toolbar never turns your camera on. The list is updated whenever Settings or the webcam bubble sees your cameras. To update it yourself, say after plugging a camera in, choose **Refresh camera list**: it turns the camera on for a moment to read the names, and may ask for permission to use it.

You can also pick the **Camera** in **Settings → Recording**, which also sets the **Webcam shape** (**Squircle**, the default, **Round**, **Arch**, **Pill**, **Wide** or **Blob**, which slowly changes its outline) and whether to **Mirror webcam**. Mirroring is on by default, so you see yourself as in a mirror and pointing at the screen points the right way; turn it off when there's writing behind you, which would read backwards. You can hide and show the bubble while you record from the [toolbar's menu](/grab-it/recording/toolbar/#the-menu).

### Background

To keep your room out of a recording, set **Background** in **Settings → Recording**, under **Webcam shape**:

- **None**, the default, shows your camera as it is.
- **Blur** blurs everything behind you. **Blur amount** sets how much, from a hint at 1% to 100%; it starts at 50%.
- **Colour** puts a solid colour behind you, dark grey until you pick another.

Grab-it finds you in each camera frame with a small model it ships with, on your computer: nothing is downloaded and no frame leaves it. Until it has found you in the first frame, the bubble keeps its starting pulse, so your room isn't shown. On a slow computer it skips frames rather than slowing your camera. If it can't run, the bubble shows your camera as it is for the rest of the recording.

## Clicks

The **Show clicks** switch draws a ring wherever you click, which grows and fades in half a second. It's drawn into the recording itself, not shown on your screen.

## Keys

The **Show keystrokes** switch shows the keys you press as a label at the bottom centre of the recording, like `⌘ ⇧ 4` on macOS or `Ctrl Shift 4` on Windows and Linux. Letters and punctuation follow your keyboard layout. Letters typed one after another join into words, up to the last 24 characters; a shortcut, a click or a short pause starts a new label. A modifier pressed on its own shows nothing. The label stays for a moment after the last key, then fades.

:::caution
On macOS, keys typed into a password field are left out. Windows and Linux can't tell when you're typing a password, so turn **Show keystrokes** off before you type one. That works while you record too, in **Settings → Recording**.
:::

## Countdown

The countdown is **Off**, **3 s**, **5 s** or **10 s**. In Capture & record… it's in **Recording options**, its seconds show on that button once set, and `8` steps it too. Record on its own has a countdown button on the toolbar instead. With a countdown, the recording toolbar counts down and the number shows big in the middle of the area, giving you time to get ready. Press **Cancel** on the toolbar during the countdown and nothing is recorded.

## Only in Settings

**Settings → Recording** also has:

- **Size**: **Up to 1080p**, the default, or **Full size**. See [Format](#format).
- **Show cursor**: on by default. Turn it off to leave the pointer out of the recording.
- **Frame rate** and **Audio**: the same choices as the setup toolbar's format and sound.
- **Remove background noise**: the same as the switch in **Recording options**.

See [Settings](/grab-it/reference/settings/) for the rest.
