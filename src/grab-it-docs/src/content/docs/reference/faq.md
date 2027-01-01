---
title: FAQ
description: Answers to common questions about Grab-it.
sidebar:
  order: 7
---

## Is Grab-it free?

Yes. Grab-it is free and open source, with no account and no subscription.

## Does Grab-it need the internet?

No. Capturing, editing, recording, reading text in images and searching all work offline. Grab-it goes online only to check for updates and download them, to download ffmpeg the first time it starts, to download the [speech model](/grab-it/video-editor/captions/#the-speech-model) the first time you transcribe a recording, and to use a cloud AI if you choose one. See [Privacy](/grab-it/reference/privacy/).

## Where are my captures?

Screenshots are PNGs under `originals` in your save folder, `Pictures/Grab-it` by default. Recordings are under `recordings`. [Settings → General](/grab-it/reference/settings/#general) lets you change the save folder or organise new files by month. Click **Show in folder** in the Library to go straight to a file.

## Can I edit a capture again later?

Yes. Your annotations are kept beside the capture, so opening it from the Library brings them back, still editable.

## Do I need AI?

No. Reading text in images, search and Capture text all work without it. AI adds descriptions and categories, and tidies up captured text. See [AI](/grab-it/ai/).

## Can I keep everything on my computer and still use AI?

Yes. Run a model with [Ollama](https://ollama.com) and pick the **Ollama** preset in **Settings → AI integration**. See [Providers](/grab-it/ai/providers/#run-a-model-on-your-computer-with-ollama).

## How do I record my screen?

Pick **Record** from the tray menu or Capture & record…. See [Record your screen](/grab-it/recording/record/).

## Can I script Grab-it?

Yes. `--open` opens a window or starts a capture, and commands such as `grab-it shot` and `grab-it record` take screenshots and recordings once you turn on **Let AI agents use Grab-it**. See [Command line](/grab-it/reference/command-line/).

## How do I update?

Grab-it checks for updates by itself and the Grab-it window offers to install them. See [Updates](/grab-it/get-started/updates/).
