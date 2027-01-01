---
title: Wayland
description: What works differently on Linux desktops running Wayland, and why.
sidebar:
  order: 13
---

Most Linux desktops today (GNOME and KDE Plasma among them) run **Wayland**. Wayland doesn't let any app read the screen or listen for keys by itself. Only the desktop may, and apps ask it through *desktop portals*. Grab-it does that, so it works on Wayland, with a few differences.

:::tip
Not sure? Run `echo $XDG_SESSION_TYPE` in a terminal. It prints `wayland` or `x11`. On X11 everything works as described on the other pages.
:::

## Hotkeys

Grab-it's hotkeys are registered through your desktop's global shortcuts, so the first time your desktop may ask you to confirm them. Your desktop keeps its own list of them from then on. To change a hotkey, change it there:

| Desktop | Where Grab-it's hotkeys are |
| --- | --- |
| GNOME | **Settings → Apps → Grab-it → Global Shortcuts** |
| KDE Plasma | **System Settings → Keyboard → Shortcuts → Grab-it** |

A hotkey you change only in Grab-it's [Settings](/grab-it/reference/settings/) doesn't reach the desktop. When the two differ, or a hotkey has no keys, Welcome and **Settings → Hotkeys** say which ones and where to change them.

- **GNOME** uses `PrintScreen`, `Alt + PrintScreen` and `Shift + PrintScreen` for its own screenshots, so they don't reach Grab-it. Free them in GNOME's **Settings → Keyboard → View and Customise Shortcuts**, then restart Grab-it, or give Grab-it other keys.
- **KDE Plasma** uses `PrintScreen` and `Shift + PrintScreen` for Spectacle, when that is installed. If you cancel KDE's question about Grab-it's hotkeys, it doesn't ask again: set them in System Settings.

If your desktop doesn't support hotkeys for apps, the tray menu still starts every capture.

## Captures

On most desktops, the desktop's own screenshot picker shows instead of Grab-it's overlay. KDE Plasma's picker can't pick an area, so there Grab-it takes a picture of the screen and shows its own overlay to pick from:

| Capture | On Wayland |
| --- | --- |
| **Region**, **Text** | The desktop's picker asks for the area. On KDE Plasma, drag over the area in Grab-it's overlay |
| **Window** | The desktop's picker asks for the window. On KDE Plasma, drag around it in Grab-it's overlay, because apps can't see where other windows are |
| **Monitor** | The desktop's picker asks for the monitor |
| **Screen** | Captures straight away, with no picker. The desktop may ask for your permission the first time |
| **Capture & record…** | The same as Region; there's no toolbar |
| **Pick a colour** | The desktop's own colour picker shows |
| **Repeat last region** | Not available: the desktop always asks you to pick |
| **Record** | Not available yet |
| **Step capture** | Not available: apps can't watch clicks |

If you answered **Deny** when your desktop asked to allow screenshots, captures fail with a message that the permission is missing. To allow it:

- **GNOME**: turn on **Screenshots** in **Settings → Apps → Grab-it**.
- **KDE Plasma**: set **Take screenshots** to **Allow** in **System Settings → Security & Privacy → Application Permissions → Grab-it**.

Backing out of the picker simply cancels; it isn't an error.

The finished capture is copied, saved and shown on the Quick Access card as usual. Grab-it keeps its own copy and removes the file the desktop wrote.

## Quick Access and pins

Your desktop decides where Grab-it's windows go, because Wayland doesn't let an app place its own:

- **The Quick Access card** opens where the desktop puts it, often the middle of the screen. The **Position** setting has no effect. Your desktop may also give it the keyboard, so click back into your own window before you type on.
- **A [pin](/grab-it/capture/more-tricks/#-pin)** can be covered by other windows. To keep it on top, click it, open the desktop's window menu and choose **Always on Top** (GNOME, `Alt + Space`) or **More Actions**, then **Keep Above Others** (KDE Plasma, `Alt + F3`).
- **The arrow keys** don't move a pin. Drag it instead.
