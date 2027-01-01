---
title: Region
description: Drag over any part of the screen, click a window, or click the desktop for the whole display, with a pixel magnifier, squares and moving.
sidebar:
  order: 3
---

**Capture region** is the capture you'll use most. Press `PrintScreen` (on macOS `⌘ ⇧ 2`), or pick **Capture region** in the tray menu.

![Dragging a region over a window: the rest of the screen dims and the size shows at the corner.](../../../assets/capture/region-overlay.png)

**Settings → After a capture → Show the toolbar for region captures** is off by default. Turn it on to open the [Capture & record…](/grab-it/capture/all-in-one/) toolbar with **Capture → Region** picked and no area selected. Draw a new region, then press `Enter` or click **Capture**. You can also set a timer or switch to another mode.

Every monitor freezes at once and dims, so menus, tooltips and videos stay exactly as they were. On macOS the overlay covers the menu bar, notifications and floating panels too, so nothing draws over the frozen screen. Each monitor gets its own overlay, so you can drag on whichever one you like.

## Drag a region

1. Press down where one corner should go and drag to the opposite corner. The size of the selection, in the pixels the capture will have, shows beside it.
2. Let go to capture the region. If the toolbar is on, the selection stays in place until you confirm it.

While you drag:

| Key | What it does |
| --- | --- |
| `Shift` (hold) | Keeps the selection square |
| `Space` (hold) | Moves the whole selection instead of resizing it, then let go of `Space` to carry on resizing |
| `Esc`, or right-click | Cancels; nothing is captured |

When the toolbar is off, a hint at the top of the screen lists these keys too. It fades after 2 seconds, or as soon as your pointer comes near it, and shows again only if something goes wrong.

## With the keyboard

Press an arrow key to place a selection over the middle of the display with the pointer. The arrow keys then move it, and with `Alt` (`⌥`) they resize it; hold `Shift` for bigger steps. Press `Enter` to capture it. **Capture text**, **Record** and **Capture & record…** work the same way.

## The magnifier

A magnifier follows your pointer. It shows the pixels around it, enlarged, with the pixel under the pointer marked in the middle, its colour as a hex code and its position. Use it to start and end a selection on exactly the right pixel.

## Or click a window

A press that barely moves (less than a few pixels) is a click, not a drag. Hovering outlines the window under the pointer and lifts the dim from it, so you see exactly what you'll get; click it to capture that window as it looked when the screen froze. See [Window](/grab-it/capture/window/).

## Or click the desktop

When the pointer is over anything that isn't a window, such as the wallpaper or a desktop icon, the dim clears from the whole display and its edge is outlined. Click there to capture the whole display you clicked on, as it looked when the screen froze. Only that display is captured, and it's captured at once, even with the toolbar on.

## What you get

The capture is copied, saved and shown on the [Quick Access card](/grab-it/capture/first-capture/#the-quick-access-card), as every capture is. Grab-it also remembers the area, so [Repeat last region](/grab-it/capture/repeat/) can capture it again, and [Capture & record…](/grab-it/capture/all-in-one/) offers it as its starting selection.

On monitors with different display scales, each overlay fills its own monitor and each region is captured at that monitor's full resolution.

:::note
On Wayland your desktop's own screenshot picker shows instead of Grab-it's overlay, except on KDE Plasma. See [Wayland](/grab-it/capture/wayland/).
:::
