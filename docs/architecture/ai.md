# AI

This covers the optional vision-model features (descriptions, tidied text and annotation suggestions), the providers behind them, and the connection through which AI agents use Grab-it. Text recognition runs locally and is in [library.md](library.md#the-queue).

## Files

Rust paths are under `src/grab-it/src-tauri/`, frontend paths under `src/grab-it/src/`.

| Path | What it owns |
| --- | --- |
| `src/ai.rs` | `ai::ask`, endpoint requests, error wording, the description queue, connection test and model list |
| `src/ai_cli.rs` | Finding and running Claude Code and Codex |
| `src/tidy.rs` | Tidying captured text: prompt, reply, JSON indentation |
| `src/annotate.rs` | Annotation suggestions: prompt, text regions, placement |
| `src/settings.rs` | `AiSettings` and where the API key is stored |
| `src/keychain.rs` | The operating system's credential store |
| `src/drawing.rs`, `drawing/DrawingWindow.tsx` | The hidden window that draws an edited capture before it is described |
| `src/net.rs` | `tls_config`, used for every HTTPS request Grab-it makes itself |
| `src/control.rs` | The local socket or pipe that agents connect to |
| `src/agent.rs` | What each agent request does |
| `src/cli.rs` | The `grab-it shot`, `record`, `gif`… commands |
| `agent-skill/SKILL.md` | The skill installed for agents, compiled into the app |
| `settings/AiSection.tsx`, `settings/AgentsSection.tsx` | **Settings › AI integration** |
| `settings/api.ts` | `ENDPOINT_PRESETS` and the settings types |
| `editor/AiAnnotatePanel.tsx`, `editor/aiAnnotate.ts` | The editor's **Annotate with AI** popover; turning suggestions into shapes |

## When AI may be used

- **AI is off until the user turns it on, and Grab-it never turns it on itself.** Every feature checks its setting in the backend at the moment it runs. Work that sends more than once, or that waits first, asks `current_settings` again before each request and never keeps an earlier answer: a step guide for every click, and the queue after it has drawn an edited capture. `complete` asks `Clients::wanted` before it repeats a request, so that nothing is sent again once the settings have changed.
- `ai.enabled` (**Use an AI provider**) allows any use. Annotate with AI needs only this, as the user asks for it each time.
- `AiSettings::describes()` also needs `automaticDescriptions`. It covers the Library queue and the drafts in step guides.
- `AiSettings::tidies_text()` also needs `tidyText`. It does not depend on descriptions.
- `automaticDescriptions` counts as on when it is missing from `settings.json`, because older versions had one switch for everything. Settings starts it off when a user sets up a provider for the first time.
- A missing `provider` means the endpoint, for settings saved before there were providers. An unknown one from a newer version reads as none and does not make the settings unreadable.
- The AI page is a draft until **Save**. When a save would start describing captures that already exist, the page says how many and asks first. With **Only describe new captures** (`newCapturesOnly`), `settings_saved` marks them skipped before the settings lock is released, so that the queue cannot start on one. A capture that a rescan finds, one that comes back, and a duplicate are then skipped as well (`skip_found_captures`, `Library::skips_found`): a file that was found, not taken, may be years old, and sending it cannot be undone. Only a capture Grab-it has just taken waits in the queue. A temporary Library always skips what it finds, as it would otherwise send every capture again at each start.
- `noticePending` makes the Library show its one-time notice about AI. Only `finish_first_run` sets it, and a save from a Settings page opened earlier cannot bring it back.
- Images go only to the provider the user chose. A new request to anywhere else needs an entry on the [privacy page](../../src/grab-it-docs/src/content/docs/reference/privacy.md).

## Providers

`ai::ask` is the one way to a provider. It takes a system text, a prompt, a PNG, a strict JSON schema and a token budget, and returns the reply's JSON text. A new feature should go through it, to share the error handling and the reasoning retry.

### Claude Code and Codex

- Grab-it runs the user's own signed-in CLI and stores no credentials for it. The default Claude model is `haiku`; Codex uses its own default unless one is set. The author stored with a description is `claude-code/<model>`, or `codex` with `/<model>` when one is set.
- Each run starts in a new, empty temporary folder, so that the CLI picks up no project files or instructions. Claude Code gets no tools or MCP servers and saves no session. Codex runs read-only and ephemeral. Only the user can open the folder, and the prompt goes through standard input, because other accounts on the computer can read a process's arguments.
- `CLAUDECODE` is removed from the environment, or Claude Code takes the run for a nested session and refuses.
- Codex writes its reply to a file, and its reason for failing is at the end of standard error after the progress lines, so the tail is what users see.
- Output is limited to 4 MiB and read on separate threads, so that a full pipe cannot block the CLI. The process is killed at the timeout.
- The end of the output is not waited for once the program has ended, because a program that it, or the login shell, left running holds the pipe open. What was written is read until the pipe has been quiet for a second (`QUIET_AFTER_EXIT`). What was left running is not killed, as it may be the user's.
- Desktop apps start with a short `PATH`. `ai_cli.rs` looks in its own `PATH`, then the login shell's (asked once, for at most 3 seconds), then the usual install folders. The CLI's own folder goes first in the child's `PATH`, so that an npm-installed `claude` finds its `node`.
- The CLI is looked up again before each queued capture, so installing it needs no restart.

### OpenAI-compatible endpoints

- The request is `POST <endpoint>/chat/completions`, with the key as a bearer token when there is one. An endpoint on this computer is reached past any proxy set in the environment, which could not reach it and would be given the key and the pictures.
- Certificates are checked against the operating system's store (`net::tls_config`), so that proxies that inspect TLS work. Use it for any new HTTPS client.
- Servers support different fields. When a 4xx reply names `response_format`, `max_tokens` or `temperature`, that field is dropped and the request sent again. The prompt therefore describes the JSON as well as the schema does.
- `ENDPOINT_PRESETS` fills in the URL and is recognised by the URL alone; nothing else is saved. Anthropic's has `listsModels: false`, because its model list does not accept a bearer token.
- Choosing a preset with another URL clears the key in the draft, since a key belongs to the server it was typed for.
- **List models** leaves out embedding and reranking models. It opens a menu, not a `datalist`, which would hide every model that does not start with the current text.
- The servers and models that have been tried are listed on the docs site's [AI providers page](../../src/grab-it-docs/src/content/docs/ai/providers.md#what-has-been-tested). Update it when you test another.

### Budgets and reasoning models

| Use | Tokens | Timeout |
| --- | --- | --- |
| Library description | 400 | 300 s |
| **Test connection** | 400 | 90 s |
| Step guide description | 120 | 120 s |
| Annotate with AI | 2,000 | 120 s |
| Tidy text | 8,192 | 120 s |

- For an endpoint, the timeout applies to each network phase of each request (connecting, sending, waiting, reading), not to the whole call. The queue's is long because vision models on a CPU take minutes. For a CLI it covers the whole run.
- **Test connection** uses the same budget as descriptions, so that a passing test means descriptions have room.
- A reasoning model can spend the whole budget thinking and return no answer. `ask` then retries once with `raised_budget`: double, at least 2,048 and at most 8,192. Tidying starts at the limit and is not retried.
- `Clients::reasoning` remembers which model needed the raise, for as long as that `Clients` lives. The description queue keeps one while the app runs and a step guide keeps one per guide. Tidying, annotating and testing make a new one each time, so there a reasoning model pays for the failed attempt on every use.
- No cap guarantees an answer from a reasoning model, and servers name the setting that turns reasoning off differently, so Grab-it sends none. The user guide tells people to turn it off in their server.

### Errors

- `AiError::Image`, `AiError::Undrawn` and `AiError::Response` concern one capture: it is marked failed and the queue goes on. With `AiError::Away` the file could not be reached, and the capture [stays waiting](library.md#the-queue) while the queue goes on. `AiError::Endpoint` concerns the provider: the queue stops and the capture stays waiting.
- `AiError::Refused` can be either. A 400, 413 or 500 may mean a picture that is too large or was flagged, or a provider that is set up wrong, and servers word them too differently to tell. So the queue sets the capture aside and tries the next one (`Refusals`). Once another capture has been described, the refused one is sent once more, and a second refusal marks it failed. Three refusals in a row, or nothing else to try, stop the queue with every capture still waiting. After that, captures that were not refused go first, or three bad ones would hold up the rest for good.
- The Library says which capture failed, and why, when the queue is done: an idle `AiStatus` with an `error`. It stays until a later capture has been described.
- A budget that is still too small after the raise is an `Endpoint` error, as every capture would fail the same way.
- `endpoint_error` puts what the user can fix first, then the server's own text after `Details:`.
- A model without vision is recognised by the server's message. The model's name is taken out of that message first, since a name such as `llama3.2-vision` would match by itself.
- **Test connection** sends a bundled image with the unsaved draft and stores nothing. It cannot detect a server that silently drops the image, or one that answers with whichever model is loaded (LM Studio and llama.cpp do).

## The API key

How the key is stored, and how a save changes it together with its endpoint, is in [settings.md](settings.md#the-api-key). Two rules matter to code here:

- **A key is never sent to another endpoint than the one it was saved for.** Change both only through `SettingsStore`.
- The account is `ai-endpoint-<hash of the endpoint URL>-<slot>` in the service `com.kerwincarpede.grabit`. The old name, `ai-endpoint-api-key`, is still read until the key or endpoint next changes. Changing either name loses users' keys.

## Descriptions

- One thread (`grab-it-ai`) describes captures, newest first and one at a time, once their text has been read or has failed. The recognised text goes with the image.
- **A capture with edits is sent as the user edited it, never as it was taken**, since a cover or a crop may hide something. `edits_of` counts any annotations sidecar as edits, even one that cannot be read. The editor's renderer is the only one that draws every edit, so `drawing::draw` opens a hidden window for the capture, which draws it as the Library's Copy does and hands the picture back. The window is destroyed afterwards.
- Its text is read again from that picture, so that it holds nothing the picture does not show. Its window title is left out, because it often repeats what was covered.
- **Where that cannot be done, nothing is sent** and the capture is marked failed: the sidecar cannot be read, an added image is missing, an edit comes from a newer version (`whole` in `renderCapture`), or the window does not answer within 60 seconds.
- The sidecar's time is compared before and after drawing. Edits saved meanwhile, or AI settings that changed, send the capture through the queue again.
- Images are reduced to 1,568 px on the long side (`MAX_IMAGE_EDGE`), the size at which several vision APIs would shrink them anyway.
- The library is not locked during a request. `step` checks that the capture is still waiting before it stores the reply, so the answer for a capture that was deleted or cancelled meanwhile is dropped. Cancelling does not interrupt the request in progress.
- After a provider error the queue tries again when the settings change, when the user asks for a description, or on a new capture at least 60 seconds later (`RETRY_AFTER`). It does not poll.
- Changing the provider or model does not redo old captures. **Analyse all again…** does. A capture keeps its old description until the new one arrives.
- `CATEGORIES` is copied in `library/api.ts`; change both. A category the model invents becomes `other`.

## Tidied text

- **Capture text** copies the recognised text at once and tidies it afterwards, so the provider never delays the copy. The region's image goes with the text as a hint, because the model can see layout that OCR loses.
- The tidied text replaces the clipboard only while the clipboard still holds the recognised text. When the card has been closed or replaced, the late answer is dropped. When tidying fails, the recognised text stays.
- With tidying on, a failed or empty OCR is not yet an error, as the model may still read the image.
- `indent_json` re-indents valid JSON token by token. Parsing and printing it would reorder keys and round long numbers. Invalid JSON is left as the model wrote it.
- `FORMATS` is copied as `TEXT_FORMATS` in `quick/api.ts`; change both.
- Text around a code is not tidied; see [library.md](library.md#codes).

## Annotate with AI

- The backend sends the **original** capture, without the user's edits, so that suggestions refer to what was captured. This includes details the user has blurred. The user guide says that edits are left out, so keep the two in step.
- OCR lines go with the prompt as numbered regions (`t1`, `t2`…) in the pixels of the image sent. When a capture has not been read yet, it is read then; when OCR fails, the request goes on without regions.
- **A region that the model names wins over the box it gives.** Regions are measured, while models place boxes loosely and often put a label on top of the text it describes. Exact text that occurs once also counts as a region; text that occurs more than once does not say which one is meant.
- A suggestion that cannot be placed is dropped and counted, and the popover says how many.
- Suggestions are in the capture's original pixels. `aiAnnotate.ts` maps them through the document's cuts each time they are drawn and again when they are applied, so that cutting out a band while they are shown does not move them.
- **Apply** adds ordinary shapes in one undo step. Nothing about AI is saved in the sidecar. **Cancel** only ignores the reply; the provider still finishes.

## Agents and the control connection

### Security

- `agentAccess` (**Let AI agents use Grab-it**) is off by default. It is checked before a request is parsed, and again whenever a request has waited or worked for a while: during a delay, before anything is saved, and before the reply. Ask `control::allowed` each time rather than keep its answer. Turning it off also stops a recording an agent is making, and keeps what was recorded, so that the user can see it.
- **An agent can stop only its own recording** (`Session::by_agent`), and the error it gets while the user records must not suggest `stop`.
- Only the user who runs Grab-it can connect. On Unix this is a socket, `control.sock` in the app data directory, with mode 0600. macOS cannot create it with that mode, so it is set straight after. On Windows it is a named pipe whose security descriptor admits only its owner.
- **A notice always tells the user what an agent captured or recorded**, whatever the notification settings. Captures are tagged `agent` in the Library. They are never copied to the clipboard or opened.
- Agent recordings have no sound, webcam, clicks or keystrokes (`AgentOptions::apply`), whatever the user's recording settings.

### Protocol and command line

- A connection carries one line of JSON each way: a request of at most 64 KiB, then `{"ok": true, "result": …}` or `{"ok": false, "error": …}`. Each has its own thread, since a delayed screenshot holds its connection open.
- `lib.rs::run` handles the commands before it builds the Tauri app. Otherwise the single-instance plugin would pass the arguments to the running copy and the terminal would get no answer.
- When nothing answers, the command starts Grab-it and tries for 15 seconds. In an AppImage it starts `$APPIMAGE`, because the mounted program disappears when the command ends. It passes `--background`, so that when two commands start Grab-it at once, the copy that loses exits without opening the Library.
- On Windows the command stops its own output handles from being inherited before it starts Grab-it. Otherwise the app would hold the caller's pipe open, and a program that reads to the end of the output would wait until Grab-it quits.
- The socket's path is worked out without Tauri (`data_dir_from`), because the command line has no app handle. It must stay equal to Tauri's app data directory.
- A leftover socket file is replaced on start. That is safe because only one copy of the app runs.
- Results are one line of JSON on standard output, errors go to standard error, and the exit code is 0, 1 (failed) or 2 (wrong arguments). Agents rely on these, so treat them as a public interface.
- The Windows release has no console of its own. `cli.rs` attaches to the terminal's only when output is not already a pipe or file, so that it does not take output away from the agent. After reporting a wrong `--open` it lets go of the terminal again, or closing the terminal would end the app.
- File arguments are made absolute by the command, as the app has another working directory.

### Limits

- On Wayland only `gif` and `frames` work. The others need to capture without asking, and the portal always asks.
- `--region` is in desktop coordinates, and the display that holds most of it is captured. `--window` takes an id first, then the frontmost window whose app or title matches.
- `frames` does not seek to the middle of the first part, because a seek drops a frame that began earlier, and a GIF may show its first frame for most of its length. The `fps` filter starts there instead. `round=up` gives the frame on show at each moment, and `tpad` keeps the last one on show to the end. ffmpeg knows no length for a GIF of a single frame without a delay, so `is_still_gif` counts its frames.
- Each request has its own thread, so a working file needs a name that no other request can get in the same millisecond (`sheet_path`).
- A recording falls back to GIF when ffmpeg is not ready, as in [recording.md](recording.md).

### The skill

- **Install skill** writes `SKILL.md` to `~/.agents/skills/grab-it/` and `~/.claude/skills/grab-it/`, with `{{GRAB_IT}}` replaced by this copy's path. A file there without `SKILL_MARK`, a phrase every version of the template has had, is the user's own: nothing is written and the message names it. Keep the phrase when you change the template.
- `skill_status` compares the installed text with what it would write now. A moved app and a changed template both offer the user a new install.
- When you change a command or its output, change `agent-skill/SKILL.md` in the same pull request. How to try the commands in development is in [development.md](../development.md).
