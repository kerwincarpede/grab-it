# Writing standards

These cover UI text, the docs site, the developer docs in `docs/` and PR titles.

## Voice

- Write to the person using it, in plain words and short, complete sentences: "Drag a box over anything you don't want to share."
- Use British spelling in prose: colour, licence, organise. Identifiers keep their own spelling.
- Name UI elements exactly as they appear, in bold: **Settings → AI integration**, **Check for updates…**.
- Write keys as they are labelled, in code: `PrintScreen`, `⌘ ⇧ 2`. Give each platform's key where they differ.

## No comments in code

Source files, scripts, stylesheets, workflows and config carry no comments and no docstrings. Use names, types and tests to say what code does. Put a reason the code cannot show (an invariant, a platform quirk, an ordering, a security rule) in the subsystem's page in `docs/architecture/`, in the same PR.

The exceptions are lines that tools read: shebangs, `/// <reference>`, `@ts-check`, `@ts-expect-error`, `eslint-disable` and `shellcheck` directives, licence notices in vendored files, and whatever `npm run bindings` writes into `bindings.ts`.

## Keep the docs true

- A change users can see updates the docs site (`src/grab-it-docs/src/content/docs/`) in the same PR: the feature's page, and `reference/keyboard-shortcuts.md`, `reference/settings.md` or `reference/privacy.md` where it touches them.
- A change to how something works updates its page in `docs/architecture/`. State each fact on one page and link to it from others.
- Keep developer docs to what the code does not show at once: constraints, reasons, formats and platform limits.
- Describe what Grab-it does today. Check claims against the code, and leave out plans and history.

## PR titles

- Use a Conventional Commits prefix and a short description a user would understand: `feat: Add the Magnify tool`, `fix: Keep Library items selected after editing`. The prefix picks the version bump, so keep it in the merge commit message.
- Release notes and the update prompt show the description without its prefix, and omit `ci`, `docs`, `chore`, `build`, `refactor`, `style` and `test` entries.
