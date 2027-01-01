---
title: Settings
description: Every setting in Grab-it, page by page, with its default.
sidebar:
  order: 2
---

Open **Settings** from the Grab-it window's sidebar, with `⌘ ,` (`Ctrl + ,` on Windows and Linux) in the Grab-it window, from the gear in the Grab-it panel, or from **Settings…** in the tray menu. Settings has a page for each part of Grab-it, listed on its left.

![Settings open at Hotkeys, with the capture hotkeys.](../../../assets/reference/settings-hotkeys.png)

Most changes save as soon as you make them. Hotkeys save when you press **Save hotkeys**, and an AI endpoint's URL, model and key when you press **Save**.

## General

| Setting | Default | What it does |
| --- | --- | --- |
| **Show Grab-it in the Dock** (macOS) | Off | Off, Grab-it lives in the menu bar only. On, click its Dock icon to open the Grab-it window. Copies installed before this default changed keep their choice. |
| **Start Grab-it when you sign in** | Off | It waits in the menu bar or tray, ready for your hotkeys. |
| **Save folder** | `Pictures/Grab-it` | Click **Change…** to choose where Grab-it saves new screenshots and recordings. Screenshots go in `originals` and videos and GIFs in `recordings`. Export dialogs open here until you choose an export folder. The image editor, Library and guide then remember that folder together. |
| **Organise by month** | Off | Save new files in folders such as `originals/2026-11` and `recordings/2026-11`. The month comes from the local date in the filename. |
| **Include app names in filenames** | Off | When Grab-it can identify the app in a screenshot or a window recording, it adds the app name after the date and time, for example `2026-11-24 14-32-08 – Firefox.png`. |
| **Update channel** | Stable | Which releases Grab-it updates to. **Stable** gets updates after they’ve been tried on Edge. **Edge** gets new features and fixes sooner, with a higher chance of bugs, and shows an **Edge** badge by the version. Leaving Edge keeps your version until Stable passes it. See [Updates](/grab-it/get-started/updates/#stable-and-edge). |

Both **Save folder** options apply to future saves. Earlier files stay where they are, and the Library shows files from both layouts together.

## Appearance

**Text size**

| Setting | Default | What it does |
| --- | --- | --- |
| **Grab-it window** | 110% | Scales the Library, Settings and every dialog: text, buttons and thumbnails, from 85% to 130% in steps of 5. `⌘ +`, `⌘ −` and `⌘ 0` (`Ctrl` on Windows and Linux) change it too. |
| **Menu bar hub** | 110% | The panel under the Grab-it icon grows with it. |

**Popup after a capture**

| Setting | Default | What it does |
| --- | --- | --- |
| **Position** | Bottom right | Which corner of the screen the Quick Access card appears in. Has no effect on [Wayland](/grab-it/capture/wayland/#quick-access-and-pins). |
| **Show it for** | 8 seconds | 3, 5, 8, 12, 20 or 30 seconds, or *Until I close it*. Resting the pointer on it keeps it open. Errors stay at least 10 seconds. |

## After a capture

**When a capture is done**, Grab-it can:

- **Show Quick Access** (the default): a small preview in the corner with Copy, Annotate, Pin and more. It goes away by itself.
- **Open the editor**: go straight to annotating every capture.
- **Do nothing**: save quietly. Find the capture in the Library or with the tray's **Show last capture**.

**Copy every capture to the clipboard** (on by default) lets you paste it straight into a chat, a document or an issue.

**Play a sound when copying** (on by default) plays a Holga shutter sound when
Grab-it successfully copies to the clipboard. It covers captures and manual
copies from the editor, Library and Quick Access, including text, codes,
colours, file paths, files and guides. A capture saved without copying and an
automatic AI replacement of text already copied by OCR are silent.

**Volume** (50% by default) sets how loud the sound plays, from 0% to 100%.
It saves when you let go of the slider and stays available while the switch is
off. At 0% nothing plays. Turning the sound off keeps it off after updates.

Select the play button beside the switch, **Preview sound**, to hear it at the
chosen volume while the switch is off or on. Both clipboard confirmations and
preview are silent during countdown, recording and pause, and the play button
is unavailable then.

**Toolbar**

| Setting | Default | What it does |
| --- | --- | --- |
| **Show the toolbar for region captures** | Off | The Region shortcut and the tray's **Capture region** open the [Capture & record…](/grab-it/capture/all-in-one/) toolbar on **Capture → Region**, ready for you to draw a new area. Off, releasing the drag captures the region straight away. The Window and Screen shortcuts never show it. |
| **Show a tick in the toolbar after a capture** | Off | A green tick shows in the toolbar for a moment once the capture is copied and saved. The Quick Access card shows either way. |

## Editor

**Frame new captures with the last backdrop** (off by default): the [editor](/grab-it/image-editor/mark-it-up/) adds the backdrop you used last when it first opens a capture. The saved capture and its clipboard copy stay unframed.

**Show the pointer in new captures** (off by default): the [editor](/grab-it/image-editor/pointer/) starts with the capture's mouse pointer shown, and the clipboard copy made when you capture has it drawn in. The saved capture never has it, and you can show or hide it in the editor whichever way this is set.

## Recording

| Setting | Default | What it does |
| --- | --- | --- |
| **Save recordings as** | MP4 video | **MP4 video**: smooth video with no time limit, small enough to share. **GIF**: plays anywhere an image does; silent, about 10 fps, and at most a minute. |
| **Quality** (MP4) | High | Low, Medium or High. Higher quality looks sharper and makes bigger files. |
| **Size** (MP4) | Up to 1080p | **Up to 1080p** scales wider recordings down to 1920 pixels wide. **Full size** keeps every pixel up to 3840 wide (4K), so small text stays sharp, and makes bigger files. |
| **Frame rate** (MP4) | 30 fps | 30 or 60 fps. 60 fps makes scrolling and pointer movement smoother, and files bigger. |
| **Video encoder** (MP4) | | Whether ffmpeg is ready, and which encoder it uses. See below. |
| **Audio** | None | None, Microphone, System sound, or Microphone and system sound. GIFs are silent. System sound is offered on Windows, Linux and macOS 13 or later. |
| **Microphone** | System default | Which microphone, when Audio records one. System default follows the input chosen in your sound settings. |
| **Remove background noise** | Off | Cleans fan hum, keyboard clatter and room noise from the microphone when the recording is saved. System sound is left as it is. Needs a microphone, and GIFs are silent. |
| **Show cursor** | On | Draws the pointer into the recording. |
| **Show clicks** | Off | Draws a ring where you click, fading in half a second. |
| **Show keystrokes** | Off | Shows the keys you press at the bottom of the recording. Typed letters join into words. |
| **Show webcam** | Off | Shows your camera in a bubble over the recorded area, recorded with it. Drag it anywhere while recording. |
| **Camera** | System default | Which camera, when Show webcam is on. |
| **Webcam shape** | Squircle | Squircle, Round, Arch, Pill, Wide or Blob. |
| **Mirror webcam** | On | Shows you as a mirror would. Turn it off when there's writing behind you. |
| **Background** | None | None, Blur or Colour: what the bubble shows behind you. Your camera never leaves your computer. |
| **Blur amount** | 50% | How much the room behind you is blurred, when Background is Blur. |
| **Colour** | Dark grey | What's shown behind you, when Background is Colour. |
| **Countdown** | Off | Off, 3, 5 or 10 seconds, counted down on the recording toolbar before the first frame. |

**Show keystrokes and passwords.** On macOS, keys you type into a password field are left out, and the first recording with clicks or keystrokes on asks for **Input Monitoring** permission. Windows and Linux can't tell when you're typing a password, so turn **Show keystrokes** off before you type one.

**Video encoder.** MP4 needs ffmpeg, which isn't shipped with Grab-it. Grab-it uses one already on your computer, or downloads a build the first time it starts, showing *Downloading ffmpeg…* here. If you record GIFs, that waits until you choose MP4 or use something else that needs ffmpeg. On macOS, where there's no build to download, it asks you to install one with `brew install ffmpeg` and press **Retry**. Until ffmpeg works, recordings are saved as GIFs. Once it's ready, this row says which encoder it found, hardware encoders first.

## Storage

Grab-it can remove old captures by itself. It removes nothing until you change a **Keep** setting.

**Keep**

| Setting | Default | What it does |
| --- | --- | --- |
| **Screenshots**, **GIFs** and **Videos** | Forever | How long to keep each kind: **For 1 week**, **For 30 days**, **For 90 days**, **For 1 year** or **Forever**. Each row shows how many there are, and their size. If a shorter time would remove captures, Grab-it first says how many and asks. |

**Cleanup**

| Setting | Default | What it does |
| --- | --- | --- |
| **Remove items by** | Moving to the Trash | **Moving to the Trash** lets you restore them, and frees their space when you empty it. **Deleting permanently** frees it at once, and can't be undone. |
| **Automatic cleanup** | | Runs when Grab-it starts and once a day, and removes captures older than their **Keep** setting. |
| **Purge now** | | **Purge…** removes every screenshot, GIF or video you pick right away, whatever the **Keep** settings say. It shows how many and asks first. |

**What is never removed.** Cleanup and **Purge now** leave a capture alone if you starred it, gave it a tag or a note, or edited it, and a recording that is used in another video. Tags the AI added don't count. Files that Grab-it can't tell it made stay too; see [Cleanup leaves some old files](/grab-it/reference/troubleshooting/#cleanup-leaves-some-old-files).

You can also see and free space from the [Library](/grab-it/library/#storage).

## AI integration

AI providers and AI agents share one page. Changes to the provider and its switches take effect when you press **Save**; **Cancel** puts back what was saved. The agent settings save at once.

| Setting | Default | What it does |
| --- | --- | --- |
| **Use an AI provider** | Off | Lets Grab-it use the provider below. Off, nothing is sent. |
| **Describe captures with AI** | Off for a new setup | A vision model writes a short description, picks a category and adds up to three short tags, so you can search for what is in a capture. |
| **Only describe new captures** | On | Leaves earlier captures alone. Turn it off to describe the whole library: Save first says how many screenshots that is. |
| **Tidy up captured text** | Off for a new setup | After Capture text, the AI reads the text again, fixes what was misread, and lays out JSON, code and tables. |

**Described by** picks the provider: **Claude Code**, **Codex** or **OpenAI-compatible endpoint**, with its **Model**, and for an endpoint its **Preset** (LM Studio, Ollama, OpenRouter, OpenAI, Anthropic or Custom), **Endpoint URL** and **API key**. **List models** suggests the models the endpoint offers. **Test connection** checks the settings as typed, with a built-in test image, without saving them, and says where it sends it first. See [Providers](/grab-it/ai/providers/).

**Your library → Analyse all again…** says how many screenshots it will describe, then describes every capture again, replacing the current descriptions. **Cancel** in the Library stops it.

Settings from an earlier version are kept: a provider you had on stays on, with the same model, API key and switches.

**Command line**

| Setting | Default | What it does |
| --- | --- | --- |
| **Let AI agents use Grab-it** | Off | Lets the [grab-it commands](/grab-it/reference/command-line/#commands) list your displays and windows, take screenshots, record the screen and make GIFs and contact sheets from videos. Shots go to the Library tagged **agent**, with a notice for each. Off, every command fails with a message saying how to turn it on. |

**Agent skill → Install skill** writes the skill that teaches Claude Code, Codex and other agents the commands, to `~/.agents/skills/grab-it` and `~/.claude/skills/grab-it`. The row says where it's installed. See [AI agents](/grab-it/ai/agents/).

## Hotkeys

**Capture hotkeys** lists **Capture & record…**, **Region**, **Window**, **Screen**, **Capture text**, **Pick a colour**, **Open library**, **Step capture**, **Scrolling capture**, **Record**, **Pause or resume recording** and **Stop recording**. Click a field and press the new keys; `Tab` moves to the next field as usual. While a field has focus your hotkeys are paused, so pressing one records it instead of taking a capture.

Press **Save hotkeys** to use them, or **Revert** to go back. Grab-it refuses an empty hotkey, one it can't use, or the same keys for two actions. A hotkey works in every app, so it needs `Ctrl`, `Alt` or `Super` (`⌘`, `⌥` or `⌃` on a Mac), unless it's `PrintScreen`, `Pause`, `ScrollLock` or a function key. **Scrolling capture**, **Record** and the pause and stop hotkeys can have none: press `Backspace` in the field, or **Clear**. **Scrolling capture** and **Record** have none until you choose one. The pause and stop hotkeys are taken only while you record.

On Windows and Linux, a hotkey with a letter is the key that types that letter in your keyboard layout. On Linux it moves with the letter when you switch layouts, and keys such as `ö` can't be used.

If another app already holds a hotkey, this page says which one couldn't be registered. Close that app and press **Save hotkeys** to try again, or pick other keys; the tray menu always works. It also says when your keyboard, or macOS, has no such key, as for `F21` to `F24` on a Mac.

The defaults for each system are in [Keyboard shortcuts](/grab-it/reference/keyboard-shortcuts/).

:::note[Linux on Wayland]
Your desktop keeps Grab-it's hotkeys, and a change here doesn't reach it. [Change them in the desktop's settings](/grab-it/capture/wayland/#hotkeys) instead. This page says which keys differ or are missing. The recording hotkeys aren't offered, as Grab-it can't record on Wayland.
:::

## Where settings are kept

Settings are saved as `settings.json` in Grab-it's app data folder (`com.kerwincarpede.grabit`). Missing settings fall back to their defaults, so a settings file from another version still loads. An endpoint API key is kept in your system keychain, not in that file, wherever there is one.
