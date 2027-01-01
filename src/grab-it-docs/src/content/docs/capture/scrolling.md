---
title: Scrolling capture
description: Capture a whole long page or list as one image. Grab-it scrolls it for you and joins the views, or you scroll by hand.
sidebar:
  order: 11
---

Scrolling capture saves a page, document or list that is longer than the screen as one tall image. Grab-it scrolls the area and joins what it sees, so a docs page with a fixed sidebar comes out whole, with the sidebar shown once at the top.

## Start it

| From | Do this |
| --- | --- |
| The tray menu | Choose **Scrolling capture…** |
| The hub | Choose **Scrolling capture** |
| The Library | Open the menu beside **New capture** and choose **Scrolling capture** |
| Capture & record… | Choose **Scroll**, or press `7` |
| A hotkey | Set one under **Settings → Capture hotkeys → Scrolling capture**. It has none by default. |

Each one opens Capture & record… with **Scroll** already picked.

## Follow the guide

A small panel says what to do next and lets you choose who scrolls. With more than one display, it shows on the display the pointer is on, or on the one where you picked an area. It sits at the bottom of the screen, and moves out of the way if the area you pick lies under it. When the area leaves no room beside it, the panel sits inside as a single line: point at it to open the rest.

1. **Click a window or drag over the part that scrolls.** If an area is already picked, a click on a window outside it picks that window instead.
2. **Trim the edges if you like.** Drag the edges in, or use the [arrow keys](/grab-it/reference/keyboard-shortcuts/#capture-overlay). Fixed headers and sidebars are fine: they appear once, at the top.
3. **Start.** Press `Enter`, or choose **Start scrolling** in the toolbar.

The image starts at the top edge of the area, marked **Image starts here**, from what's on screen now. Grab-it doesn't scroll to the top first, so if the page isn't at the top, press `Esc`, scroll up, and start again.

**How it works** in the panel lists what to expect. **Read the guide** below that list closes Capture & record… and opens this page.

## Choose who scrolls

Beside **Who scrolls?** pick one of two. Grab-it remembers your choice for the next capture.

| Choice | Pick it for | What happens |
| --- | --- | --- |
| **Grab-it** (the default) | Hands-free capture. Best for most pages. | An arrow on the area says **Grab-it scrolls down to the end**. Grab-it moves the pointer to the middle of the area and scrolls it. Keep your hands off the mouse and trackpad. It stops at the end and saves on its own, even if something on the page keeps animating. |
| **Me** | Pages that load more as you scroll, or apps Grab-it can't scroll. | Scroll at a steady pace. If the bar says you went too fast, scroll back a little. Choose **Finish** on the bar at the top of the screen when you reach the end. |

## If you move the mouse

Moving the pointer more than 8 points from where Grab-it placed it hands scrolling to you for the rest of that capture. The bar says **You moved the mouse, so you're scrolling now. Keep going, then choose Finish.** If you scroll so fast that the views no longer overlap, it says **Too fast to join. Scroll back a little.** Scroll back until the image grows again.

If the page doesn't move when Grab-it scrolls, the bar asks you to scroll it yourself and choose **Finish**. If the views stop lining up, Grab-it first scrolls back a little and tries again. When that doesn't help, the bar says **The views stopped lining up. Scroll back a little, carry on slowly, then choose Finish.**

If Grab-it can no longer read the screen, for example because the display was disconnected, it saves what it has joined so far.

## Finish

While it runs, a capture bar at the top of the screen shows a pulsing blue dot, **Scrolling**, the stitched length so far along the scroll direction (like **4,800 px**), who is scrolling (**Grab-it is scrolling** or **You're scrolling**), a stripe for how far the image is toward its 30,000 px limit, a live preview of the newest part and what to do next. The bar stays out of the image. **Finish** or `Enter` saves one stitched image and shows **Saving…** until it is saved; **✕** (Cancel) or `Esc` throws it away. Both keys work wherever the focus is, so neither reaches the page. At 30,000 px along the scroll direction the image stops growing and the bar says **Reached the 30,000 px limit. Choose Finish to save it.**

You can't start another capture, a recording or a step capture until this one is done: it would cover the page being read. If you try, the bar asks you to finish or cancel first, and a timed capture whose time is up is skipped.

On Linux (X11) the bar moves outside the area you chose. When the area leaves it no room, it hides briefly for each view Grab-it reads.

## What it joins

- Content that moves with the page is joined in order, each part once.
- Sidebars, sticky or changing headers, and a tab title that changes don't stop it. A sidebar that never scrolls appears once, at the top, and the rest of its column is filled with its background colour.
- A video or animation that keeps playing doesn't stop it, as long as enough of the page around it can be seen. The image shows it as it was when each part was read.
- Empty stretches keep their length when Grab-it scrolls. When you scroll by hand, one taller than the area can come out shorter, because nothing in it shows how far you went.
- A window's scrollbar appears once, at the top.
- Floating elements such as chat bubbles can repeat in the image.

## Permissions and platforms

On macOS, Grab-it needs **Accessibility** permission to scroll for you. When it is off, the panel says so and offers **Open Settings**, and you scroll. See [Permissions](/grab-it/recording/permissions/#automatic-scrolling).

Scrolling capture is not available on Wayland.
