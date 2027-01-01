---
title: Updates
description: How Grab-it keeps itself up to date.
sidebar:
  order: 2
---

Once installed, Grab-it keeps itself up to date. About half a minute after it starts, and every few hours after that, it checks for a new release. When there is one, the bottom of the Grab-it window's sidebar shows **Update available**. Nothing else pops up, so open the window now and then to see it. Click **View** to read what's new since your version, then **Install and restart**. **Later** closes the list, and **Update available** stays until you install it. **Check for updates…** in the tray menu, or the refresh button next to the version at the bottom of the Grab-it window's sidebar, checks right away. If a check you asked for fails, or the one after you switch channel, **Check failed** shows there. Click it to read why and try again.

A recording running when you choose **Install and restart** is stopped and saved. You can go on working while the update downloads: Grab-it restarts only once any recording you start meanwhile, or any video export, is finished.

If the Library was open when you chose **Install and restart**, Grab-it reopens it after the update, even if it was minimised. Later launches follow your usual startup behaviour.

You can also read what changed in each version on the [Grab-it releases page](https://github.com/kerwincarpede/grab-it/releases).

## Stable and Edge

Grab-it updates from one of two channels. Pick one with **Update channel** in **Settings → General → Updates**.

- **Stable** (default) — Get updates after they’ve been tried on Edge.
- **Edge** — Get new features and fixes sooner. You may run into bugs. The Grab-it window's sidebar shows an **Edge** badge next to the version.

Switching channel forgets any update the old channel offered and checks the new one straight away. Grab-it never installs an older version, so moving from Edge back to Stable keeps the version you have until Stable passes it. The [install command](/grab-it/get-started/install/) leaves a newer copy alone as well.

Installing an older version by hand can leave it unable to read your Library. Grab-it then says so at the top of the Library, and everything is back once you update.

:::note[Older Edge copies]
If checking for updates on Edge fails, [download the newest versioned release from GitHub](https://github.com/kerwincarpede/grab-it/releases) and install it once. Older Edge copies read an update address that cannot be repaired because GitHub locked that release. Current copies find the newest published version directly.
:::

This site describes the newest build, which is the one on Edge. Stable may be a little behind, so something described here may not have reached it yet.

## Packages

Updates install the same kind of package you installed: the `.deb` or `.rpm` asks for your password, like `apt` or `dnf` would.

:::note
On macOS, updating from an older version can make macOS ask for Screen Recording permission again, once. See [Troubleshooting](/grab-it/reference/troubleshooting/#macos-captures-show-only-my-wallpaper-again-after-an-update).
:::
