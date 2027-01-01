# Frontend standards

These apply to `src/grab-it/src/`: React, strict TypeScript and Vite.

## Structure

- Every window is a route in `routes.ts` with its own folder (`library/`, `editor/`, `pin/`) that holds its component, `api.ts`, CSS and tests.
- `src/app/` holds what more than one window shares. Move code there only when a second window needs it.
- Put pure logic (geometry, history, parsing) in its own `.ts` module with its own tests, apart from the component.
- A text field that acts on `Enter` or `Escape` first returns if `isComposing` (`src/app/composing.ts`), because those keys also accept or cancel a Japanese or Chinese word that is still being typed. WebKit sends that key after the composition has ended, so `event.isComposing` alone misses it on macOS and Linux.
- A shortcut that is a letter or a mark compares `shortcutKey(event)` (`src/app/shortcutKey.ts`), not `event.key`. It is the letter the layout types, or the letter of the US key in that place when the layout types no Latin one (Russian, Greek, Hebrew, Arabic), so a French, German or Dvorak keyboard keeps the letter printed on the key. A digit compares `shortcutDigit(event)`, because a French keyboard types digits with `Shift` only.
- WebKitGTK gives a text field no undo keys of its own. `undoTypingWithKeys` (`src/app/textUndo.ts`) adds `Ctrl+Z`, `Ctrl+Shift+Z` and `Ctrl+Y` to every window on Linux. A window's own undo must leave those keys alone while someone types.
- A menu or panel closes on `Esc` through `useEscape` (`src/app/escape.ts`), so that only the one opened last closes, wherever the focus is. `closeToOpener` gives the focus back to its button, and closes first, because blurring a field would save what `Esc` should drop.

## Talking to Rust

- Only a folder's `api.ts` calls `invoke`. Components call the typed functions it exports.
- Command types are generated into `src/app/bindings.ts`. Never edit that file; change the Rust and run `npm run bindings`. Byte commands are not in it and are typed by hand as `ArrayBuffer`.
- An interface that still mirrors a Rust struct by hand keeps the struct's name. Change both sides in the same PR.
- Command names are the Rust function names (`pin_zoom`), and argument keys are camelCase.

## Styling

- Colours come from the tokens in `App.css` (`--bg`, `--text`, `--accent`), which are redefined for dark mode. Never hard-code a colour that has a token, and check new UI in light and dark.
- A window's stylesheet uses the shared tokens and does not redefine them.
- Text needs a contrast of 4.5 against what is behind it, hovered too. `--text-faint` is the faintest text allowed, and white text goes on `--solid-blue` or `--solid-red`, not on the lighter accents.
- Windows contrast themes (`forced-colors`) replace backgrounds and drop shadows, so a control whose state shows only in those needs a rule in `forcedColours.css`, in system colours. It uses `!important` because the windows' stylesheets load after it. A pressed button, a chosen radio and a `.switch` are covered already.
- Move anything that follows the pointer with `transform`, and give it no transition. For `prefers-reduced-motion`, use `transition: none`, because even a 0.01 ms transition paints a frame late.

## Tests

- Vitest with Testing Library, in files beside the code. `*.test.ts` runs in Node, which starts far faster, so pure logic goes there. `*.test.tsx` and `*.dom.test.ts` run in jsdom, for tests that need `window` or `document` (`mockCommands` does).
- The Node files share one module registry (`isolate: false`), so a test puts back any module state it changes.
- Never wait in real time. Where the page debounces, polls or fades, call `fakeTimersInEachTest()` (`src/test/fakeTimers.ts`): `waitFor` and `findBy` then move the clock, and `pass(ms)` lets time go by to check that something does not happen. With `userEvent`, use `userEvent.setup({ advanceTimers: vi.advanceTimersByTime })`.
- Rendering a window costs more than checking it. Check the facts that share a setup in one test, and put near-identical cases in an `it.each` table.
- Fake the backend with `mockCommands` (`src/test/mockCommands.ts`), which types each handler by its Rust command. Assert on the commands and payloads the page sends.
- Test what a user does and sees (role, label, text), not component internals.
- `npm run lint` must pass with no `any` and no disabled rules.
- An empty `catch` is allowed only where failure is expected and harmless.
